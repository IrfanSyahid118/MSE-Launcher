use chrono::Utc;
use launcher_net::HttpClient;
use launcher_platform::{DataPaths, SecretStore};
use launcher_storage::AccountsStore;
use launcher_types::{Account, AccountTokens, AccountType, DeviceCodeInfo, LauncherErrorPayload};
use reqwest::Method;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::sleep;
use zeroize::Zeroize;

const DEVICE_CODE_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const XBOX_USER_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MINECRAFT_LOGIN_URL: &str =
    "https://api.minecraftservices.com/authentication/login_with_xbox";
const MINECRAFT_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";
const MINECRAFT_SKINS_URL: &str = "https://api.minecraftservices.com/minecraft/profile/skins";
const SCOPE: &str = "XboxLive.signin offline_access";

pub enum MicrosoftSkinSource<'a> {
    PngBytes(&'a [u8]),
    Url(&'a str),
}

#[derive(Debug, Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct XboxClaim {
    uhs: String,
    #[serde(default)]
    xid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct XboxDisplayClaims {
    xui: Vec<XboxClaim>,
}

#[derive(Debug, Deserialize)]
struct XboxUserResponse {
    #[serde(rename = "Token")]
    token: String,
    #[serde(rename = "DisplayClaims")]
    display_claims: XboxDisplayClaims,
}

#[derive(Debug, Deserialize)]
struct XstsResponse {
    #[serde(rename = "Token")]
    token: String,
}

#[derive(Debug, Deserialize)]
struct MinecraftLoginResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Debug, Deserialize)]
struct MojangSkin {
    #[serde(default)]
    state: Option<String>,
    url: String,
    #[serde(default)]
    variant: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MojangCape {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    state: Option<String>,
    url: String,
    #[serde(default)]
    alias: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MinecraftProfileResponse {
    id: String,
    name: String,
    #[serde(default)]
    skins: Vec<MojangSkin>,
    #[serde(default)]
    capes: Vec<MojangCape>,
}

pub fn format_uuid(raw: &str) -> Result<String, LauncherErrorPayload> {
    let clean = raw.replace('-', "").to_lowercase();
    if clean.len() != 32 || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(LauncherErrorPayload::auth_failed(
            "Minecraft mengembalikan UUID profil yang tidak valid.",
        ));
    }
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &clean[0..8],
        &clean[8..12],
        &clean[12..16],
        &clean[16..20],
        &clean[20..32]
    ))
}

#[derive(Clone)]
pub struct MicrosoftAuthService {
    paths: DataPaths,
    http: HttpClient,
    accounts: AccountsStore,
    secrets: SecretStore,
    refresh_locks: Arc<std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    skin_cooldowns: Arc<std::sync::Mutex<HashMap<String, std::time::Instant>>>,
}

/// Minimum gap between two skin uploads for the same account.
const SKIN_UPLOAD_MIN_INTERVAL: Duration = Duration::from_secs(3);
/// Lockout applied after Mojang answers 403/429 (WAF or rate limit).
const SKIN_UPLOAD_BLOCKED_COOLDOWN: Duration = Duration::from_secs(90);

impl MicrosoftAuthService {
    pub fn new(paths: DataPaths, accounts: AccountsStore, secrets: SecretStore) -> Self {
        Self {
            paths,
            http: HttpClient::new(),
            accounts,
            secrets,
            refresh_locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
            skin_cooldowns: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    fn skin_cooldown_remaining(&self, account_id: &str) -> Option<Duration> {
        let mut map = self
            .skin_cooldowns
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        match map.get(account_id) {
            Some(until) if *until > now => Some(*until - now),
            Some(_) => {
                map.remove(account_id);
                None
            }
            None => None,
        }
    }

    fn set_skin_cooldown(&self, account_id: &str, duration: Duration) {
        let mut map = self
            .skin_cooldowns
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let until = std::time::Instant::now() + duration;
        let entry = map.entry(account_id.to_string()).or_insert(until);
        if *entry < until {
            *entry = until;
        }
    }

    #[cfg(test)]
    pub(crate) fn new_loopback_test(
        paths: DataPaths,
        accounts: AccountsStore,
        secrets: SecretStore,
    ) -> Self {
        Self {
            paths,
            http: HttpClient::new_loopback_test(),
            accounts,
            secrets,
            refresh_locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
            skin_cooldowns: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    fn refresh_lock_for(&self, account_id: &str) -> Arc<Mutex<()>> {
        let mut map = self
            .refresh_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.entry(account_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    fn is_expiry_still_valid(expires_at: Option<&str>) -> bool {
        let Some(exp_str) = expires_at else {
            return false;
        };
        let Ok(exp) = chrono::DateTime::parse_from_rfc3339(exp_str) else {
            return false;
        };
        exp.with_timezone(&Utc) > Utc::now() + chrono::Duration::minutes(5)
    }

    async fn sleep_or_cancel(
        dur: Duration,
        deadline: std::time::Instant,
        cancelled: Option<&Arc<AtomicBool>>,
    ) -> Result<(), LauncherErrorPayload> {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(LauncherErrorPayload::auth_failed(
                "Kode login kedaluwarsa. Mulai ulang proses masuk.",
            ));
        }
        let target = std::time::Instant::now() + dur.min(remaining);
        loop {
            if cancelled.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(LauncherErrorPayload::new(
                    launcher_types::ErrorCode::Cancelled,
                    "Proses masuk Microsoft dibatalkan.",
                ));
            }
            let now = std::time::Instant::now();
            if now >= target {
                return Ok(());
            }
            sleep((target - now).min(Duration::from_millis(100))).await;
        }
    }

    pub fn client_id(&self) -> Option<String> {
        if let Ok(env_id) = std::env::var("MS_CLIENT_ID") {
            let trimmed = env_id.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }

        let local_config = self.paths.root.join("config.local.json");
        if local_config.exists() {
            if let Ok(contents) = fs::read_to_string(&local_config) {
                if let Ok(cfg) = serde_json::from_str::<serde_json::Value>(&contents) {
                    if let Some(id) = cfg.get("msClientId").and_then(|v| v.as_str()) {
                        let trimmed = id.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
            }
        }

        let integrations = self.paths.root.join("integrations.json");
        if integrations.exists() {
            if let Ok(contents) = fs::read_to_string(&integrations) {
                if let Ok(cfg) = serde_json::from_str::<serde_json::Value>(&contents) {
                    if let Some(id) = cfg.get("msClientId").and_then(|v| v.as_str()) {
                        let trimmed = id.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
            }
        }

        // Public Minecraft device-code client ID allowlisted by Mojang.
        Some("c36a9fb6-4f2a-41ff-90bd-ae7cc92031eb".to_string())
    }

    pub async fn begin_login(&self) -> Result<DeviceCodeInfo, LauncherErrorPayload> {
        let client_id = self.client_id().ok_or_else(|| {
            LauncherErrorPayload::provider_not_configured(
                "Login Microsoft belum tersedia pada build launcher ini.",
            )
        })?;

        let res = self
            .http
            .request(Method::POST, DEVICE_CODE_URL)?
            .form(&[("client_id", client_id.as_str()), ("scope", SCOPE)])
            .send()
            .await
            .map_err(|e| {
                LauncherErrorPayload::network(format!("Gagal menghubungi server Microsoft: {}", e))
            })?;

        let status = res.status();
        let text = res.text().await.map_err(|e| {
            LauncherErrorPayload::network(format!(
                "Gagal membaca respons device code dari Microsoft: {}",
                e
            ))
        })?;

        if !status.is_success() {
            return Err(LauncherErrorPayload::auth_failed(format!(
                "Microsoft menolak permintaan kode login (HTTP {}).",
                status
            )));
        }

        let data: DeviceCodeResponse = serde_json::from_str(&text).map_err(|e| {
            LauncherErrorPayload::auth_failed(format!(
                "Microsoft tidak memberikan kode login yang valid: {}",
                e
            ))
        })?;

        Ok(DeviceCodeInfo {
            device_code: data.device_code,
            user_code: data.user_code,
            verification_uri: data.verification_uri,
            expires_in: data.expires_in,
            interval: data.interval.unwrap_or(5),
        })
    }

    pub async fn complete_login(
        &self,
        code: DeviceCodeInfo,
    ) -> Result<Account, LauncherErrorPayload> {
        self.complete_login_with_cancel(code, None).await
    }

    pub async fn complete_login_with_cancel(
        &self,
        code: DeviceCodeInfo,
        cancelled: Option<Arc<AtomicBool>>,
    ) -> Result<Account, LauncherErrorPayload> {
        let client_id = self.client_id().ok_or_else(|| {
            LauncherErrorPayload::provider_not_configured("Client ID Microsoft tidak ditemukan.")
        })?;

        let capped_secs = code.expires_in.min(3600);
        let deadline = std::time::Instant::now()
            .checked_add(Duration::from_secs(capped_secs))
            .ok_or_else(|| {
                LauncherErrorPayload::invalid_input("Durasi kedaluwarsa kode login tidak valid.")
            })?;
        let mut interval_secs = code.interval.clamp(1, 60);

        let (access_token, refresh_token) = loop {
            if cancelled
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Relaxed))
            {
                return Err(LauncherErrorPayload::new(
                    launcher_types::ErrorCode::Cancelled,
                    "Proses masuk Microsoft dibatalkan.",
                ));
            }
            if std::time::Instant::now() >= deadline {
                return Err(LauncherErrorPayload::auth_failed(
                    "Kode login kedaluwarsa. Mulai ulang proses masuk.",
                ));
            }

            let res = self
                .http
                .request(Method::POST, TOKEN_URL)?
                .form(&[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("client_id", client_id.as_str()),
                    ("device_code", code.device_code.as_str()),
                ])
                .send()
                .await
                .map_err(|e| {
                    LauncherErrorPayload::network(format!(
                        "Gagal menghubungi server Microsoft: {}",
                        e
                    ))
                })?;

            let status = res.status();
            let retry_after_secs = res
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .map(|s| s.clamp(1, 60));

            let mut text = res.text().await.map_err(|e| {
                LauncherErrorPayload::network(format!(
                    "Gagal membaca respons token server Microsoft: {}",
                    e
                ))
            })?;

            if status.as_u16() == 429 || status.is_server_error() {
                text.zeroize();
                let wait_secs = retry_after_secs.unwrap_or(interval_secs);
                Self::sleep_or_cancel(Duration::from_secs(wait_secs), deadline, cancelled.as_ref())
                    .await?;
                continue;
            }

            let mut body: TokenResponse = match serde_json::from_str(&text) {
                Ok(parsed) => {
                    text.zeroize();
                    parsed
                }
                Err(e) => {
                    text.zeroize();
                    return Err(LauncherErrorPayload::auth_failed(format!(
                        "Format respons token tidak valid (HTTP {}): {}",
                        status, e
                    )));
                }
            };

            if let Some(ref err) = body.error {
                match err.as_str() {
                    "authorization_pending" => {
                        Self::sleep_or_cancel(
                            Duration::from_secs(interval_secs),
                            deadline,
                            cancelled.as_ref(),
                        )
                        .await?;
                        continue;
                    }
                    "slow_down" => {
                        interval_secs = interval_secs.saturating_add(5).min(60);
                        Self::sleep_or_cancel(
                            Duration::from_secs(interval_secs),
                            deadline,
                            cancelled.as_ref(),
                        )
                        .await?;
                        continue;
                    }
                    "expired_token" | "code_expired" => {
                        return Err(LauncherErrorPayload::auth_failed(
                            "Kode login sudah kedaluwarsa. Mulai ulang proses masuk.",
                        ));
                    }
                    "authorization_declined" => {
                        return Err(LauncherErrorPayload::auth_failed(
                            "Login dibatalkan di browser.",
                        ));
                    }
                    other => {
                        return Err(LauncherErrorPayload::auth_failed(
                            body.error_description
                                .take()
                                .unwrap_or_else(|| other.to_string()),
                        ));
                    }
                }
            }

            let access_token = match body.access_token.take() {
                Some(tok) => tok,
                None => {
                    body.refresh_token.zeroize();
                    return Err(LauncherErrorPayload::auth_failed(
                        body.error_description.take().unwrap_or_else(|| {
                            "Token akses tidak ditemukan dalam respons Microsoft.".to_string()
                        }),
                    ));
                }
            };

            break (access_token, body.refresh_token.take());
        };

        self.exchange_and_save(access_token, refresh_token, None)
            .await
    }

    pub async fn refresh_session(
        &self,
        account: &Account,
    ) -> Result<Account, LauncherErrorPayload> {
        self.refresh_session_inner(account, false).await
    }

    pub async fn force_refresh_session(
        &self,
        account: &Account,
    ) -> Result<Account, LauncherErrorPayload> {
        self.refresh_session_inner(account, true).await
    }

    async fn refresh_session_inner(
        &self,
        account: &Account,
        force: bool,
    ) -> Result<Account, LauncherErrorPayload> {
        let lock = self.refresh_lock_for(&account.id);
        let _guard = lock.lock().await;

        // If a concurrent caller just refreshed and persisted a non-expiring token, reuse it.
        if !force {
            if let Some(latest) = self.accounts.get(&account.id) {
                if Self::is_expiry_still_valid(latest.expires_at.as_deref()) {
                    let secret_key = format!("tokens:{}", latest.id);
                    if let Some(mut secret_data) = self.secrets.get(&secret_key).await {
                        let parsed = serde_json::from_str::<AccountTokens>(&secret_data);
                        secret_data.zeroize();
                        if let Ok(tokens) = parsed {
                            let mut hydrated = latest;
                            hydrated.tokens = Some(tokens);
                            return Ok(hydrated);
                        }
                    }
                }
            }
        }

        let client_id = self.client_id().ok_or_else(|| {
            LauncherErrorPayload::provider_not_configured("Client ID Microsoft tidak ditemukan.")
        })?;

        let secret_key = format!("tokens:{}", account.id);
        let mut stored_secret = self.secrets.get(&secret_key).await;
        let parsed_stored_rt = stored_secret.as_deref().and_then(|data| {
            serde_json::from_str::<AccountTokens>(data)
                .ok()
                .map(|mut t| {
                    t.access_token.zeroize();
                    std::mem::take(&mut t.refresh_token)
                })
                .filter(|rt| !rt.trim().is_empty())
        });
        if let Some(ref mut s) = stored_secret {
            s.zeroize();
        }
        let mut refresh_token = parsed_stored_rt
            .or_else(|| {
                account
                    .tokens
                    .as_ref()
                    .map(|t| t.refresh_token.clone())
                    .filter(|rt| !rt.trim().is_empty())
            })
            .ok_or_else(|| {
                LauncherErrorPayload::auth_failed(
                    "Sesi akun Microsoft tidak ditemukan atau korup. Silakan masuk kembali.",
                )
            })?;

        let send_res = self
            .http
            .request(Method::POST, TOKEN_URL)?
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", client_id.as_str()),
                ("refresh_token", refresh_token.as_str()),
                ("scope", SCOPE),
            ])
            .send()
            .await;
        let res = match send_res {
            Ok(r) => r,
            Err(e) => {
                refresh_token.zeroize();
                return Err(LauncherErrorPayload::network(format!(
                    "Gagal menghubungi server Microsoft: {}",
                    e
                )));
            }
        };

        let status = res.status();
        let mut text = match res.text().await {
            Ok(t) => t,
            Err(e) => {
                refresh_token.zeroize();
                return Err(LauncherErrorPayload::network(format!(
                    "Gagal membaca respons server Microsoft: {}",
                    e
                )));
            }
        };

        if status.as_u16() == 429 {
            text.zeroize();
            refresh_token.zeroize();
            return Err(LauncherErrorPayload::rate_limited(
                "Terlalu banyak permintaan ke server autentikasi Microsoft. Coba lagi sebentar.",
            ));
        }

        let mut token_resp: TokenResponse = match serde_json::from_str(&text) {
            Ok(parsed) => {
                text.zeroize();
                parsed
            }
            Err(e) => {
                text.zeroize();
                refresh_token.zeroize();
                if status.is_server_error() {
                    return Err(LauncherErrorPayload::network(format!(
                        "Server Microsoft sedang bermasalah (HTTP {}): {}",
                        status, e
                    )));
                }
                return Err(LauncherErrorPayload::auth_failed(format!(
                    "Format respons refresh token tidak valid (HTTP {}): {}",
                    status, e
                )));
            }
        };

        if let Some(err) = token_resp.error.take() {
            token_resp.access_token.zeroize();
            token_resp.refresh_token.zeroize();
            refresh_token.zeroize();
            let desc = token_resp.error_description.unwrap_or(err);
            if status.is_server_error() {
                return Err(LauncherErrorPayload::network(format!(
                    "Server Microsoft sedang bermasalah (HTTP {}): {}",
                    status, desc
                )));
            }
            return Err(LauncherErrorPayload::auth_failed(desc));
        }

        let access_token = match token_resp.access_token.take() {
            Some(tok) => tok,
            None => {
                token_resp.refresh_token.zeroize();
                refresh_token.zeroize();
                if status.is_server_error() {
                    return Err(LauncherErrorPayload::network(format!(
                        "Server Microsoft sedang bermasalah (HTTP {}).",
                        status
                    )));
                }
                return Err(LauncherErrorPayload::auth_failed(
                    token_resp
                        .error_description
                        .unwrap_or_else(|| "Gagal memperbarui token Microsoft.".to_string()),
                ));
            }
        };

        let next_refresh = token_resp
            .refresh_token
            .take()
            .filter(|rt| !rt.trim().is_empty())
            .or_else(|| Some(refresh_token.clone()));
        refresh_token.zeroize();

        let latest_account = self
            .accounts
            .get(&account.id)
            .unwrap_or_else(|| account.clone());
        self.exchange_and_save(access_token, next_refresh, Some(&latest_account))
            .await
    }

    async fn exchange_and_save(
        &self,
        ms_access_token: String,
        ms_refresh_token: Option<String>,
        existing_account: Option<&Account>,
    ) -> Result<Account, LauncherErrorPayload> {
        self.exchange_and_save_with_urls(
            ms_access_token,
            ms_refresh_token,
            existing_account,
            (
                XBOX_USER_URL,
                XSTS_URL,
                MINECRAFT_LOGIN_URL,
                MINECRAFT_PROFILE_URL,
            ),
        )
        .await
    }

    async fn exchange_and_save_with_urls(
        &self,
        mut ms_access_token: String,
        mut ms_refresh_token: Option<String>,
        existing_account: Option<&Account>,
        (xbox_user_url, xsts_url, mc_login_url, mc_profile_url): (&str, &str, &str, &str),
    ) -> Result<Account, LauncherErrorPayload> {
        let mut rps_ticket = format!("d={}", ms_access_token);
        ms_access_token.zeroize();
        let xbox_req_body = serde_json::json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": rps_ticket,
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        });
        rps_ticket.zeroize();
        let xbox_res = self
            .http
            .request(Method::POST, xbox_user_url)?
            .json(&xbox_req_body)
            .send()
            .await
            .map_err(|e| {
                ms_refresh_token.zeroize();
                LauncherErrorPayload::network(format!("Gagal menghubungi Xbox Live: {}", e))
            })?;

        let xbox_status = xbox_res.status();
        let mut xbox_text = xbox_res.text().await.unwrap_or_default();
        if !xbox_status.is_success() {
            xbox_text.zeroize();
            ms_refresh_token.zeroize();
            if xbox_status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(LauncherErrorPayload::rate_limited(
                    "Terlalu banyak permintaan ke Xbox Live. Coba lagi sebentar.",
                ));
            }
            if xbox_status.is_server_error() {
                return Err(LauncherErrorPayload::network(format!(
                    "Server Xbox Live sedang bermasalah (HTTP {}).",
                    xbox_status
                )));
            }
            return Err(LauncherErrorPayload::auth_failed(format!(
                "Xbox Live menolak token Microsoft (HTTP {}).",
                xbox_status
            )));
        }

        let mut xbox_data: XboxUserResponse = match serde_json::from_str(&xbox_text) {
            Ok(data) => {
                xbox_text.zeroize();
                data
            }
            Err(e) => {
                xbox_text.zeroize();
                ms_refresh_token.zeroize();
                return Err(LauncherErrorPayload::auth_failed(format!(
                    "Format respons Xbox Live tidak valid: {}",
                    e
                )));
            }
        };

        let first_claim = match xbox_data.display_claims.xui.first() {
            Some(c) => c,
            None => {
                xbox_data.token.zeroize();
                ms_refresh_token.zeroize();
                return Err(LauncherErrorPayload::auth_failed(
                    "Klaim Xbox Live tidak ditemukan.",
                ));
            }
        };
        let uhs = first_claim.uhs.clone();
        let xuid = first_claim.xid.clone();

        let xsts_res = self
            .http
            .request(Method::POST, xsts_url)?
            .json(&serde_json::json!({
                "Properties": {
                    "SandboxId": "RETAIL",
                    "UserTokens": [xbox_data.token]
                },
                "RelyingParty": "rp://api.minecraftservices.com/",
                "TokenType": "JWT"
            }))
            .send()
            .await
            .map_err(|e| LauncherErrorPayload::network(format!("Gagal menghubungi XSTS: {}", e)));
        xbox_data.token.zeroize();
        let xsts_res = match xsts_res {
            Ok(r) => r,
            Err(e) => {
                ms_refresh_token.zeroize();
                return Err(e);
            }
        };

        let xsts_status = xsts_res.status();
        let mut xsts_text = xsts_res.text().await.unwrap_or_default();
        if !xsts_status.is_success() {
            if xsts_status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                xsts_text.zeroize();
                ms_refresh_token.zeroize();
                return Err(LauncherErrorPayload::rate_limited(
                    "Terlalu banyak permintaan ke XSTS. Coba lagi sebentar.",
                ));
            }
            if xsts_status.is_server_error() {
                xsts_text.zeroize();
                ms_refresh_token.zeroize();
                return Err(LauncherErrorPayload::network(format!(
                    "Server XSTS sedang bermasalah (HTTP {}).",
                    xsts_status
                )));
            }
            let err_msg = if xsts_text.contains("2148916238") {
                "Akun Microsoft ini merupakan akun anak di bawah umur yang memerlukan persetujuan orang tua (Xbox Family).".to_string()
            } else if xsts_text.contains("2148916233") {
                "Akun ini belum memiliki profil Xbox Live. Silakan buka xbox.com dan buat gamertag terlebih dahulu.".to_string()
            } else if xsts_text.contains("2148916235") {
                "Xbox Live belum tersedia di negara/wilayah akun Anda.".to_string()
            } else if xsts_text.contains("2148916236") || xsts_text.contains("2148916237") {
                "Akun ini memerlukan verifikasi usia dewasa (persyaratan regulasi setempat)."
                    .to_string()
            } else {
                format!("XSTS menolak token Xbox Live (HTTP {}).", xsts_status)
            };
            xsts_text.zeroize();
            ms_refresh_token.zeroize();
            return Err(LauncherErrorPayload::auth_failed(err_msg));
        }

        let mut xsts_data: XstsResponse = match serde_json::from_str(&xsts_text) {
            Ok(data) => {
                xsts_text.zeroize();
                data
            }
            Err(e) => {
                xsts_text.zeroize();
                ms_refresh_token.zeroize();
                return Err(LauncherErrorPayload::auth_failed(format!(
                    "Format respons XSTS tidak valid: {}",
                    e
                )));
            }
        };

        let mut identity_token = format!("XBL3.0 x={};{}", uhs, xsts_data.token);
        xsts_data.token.zeroize();
        let mc_req = self
            .http
            .request(Method::POST, mc_login_url)?
            .json(&serde_json::json!({
                "identityToken": identity_token
            }));
        identity_token.zeroize();
        let mc_res = mc_req.send().await.map_err(|e| {
            ms_refresh_token.zeroize();
            LauncherErrorPayload::network(format!("Gagal menghubungi Minecraft Services: {}", e))
        })?;

        let mc_status = mc_res.status();
        let mut mc_text = mc_res.text().await.unwrap_or_default();
        if !mc_status.is_success() {
            mc_text.zeroize();
            ms_refresh_token.zeroize();
            if mc_status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(LauncherErrorPayload::rate_limited(
                    "Terlalu banyak permintaan ke Minecraft Services. Coba lagi sebentar.",
                ));
            }
            if mc_status.is_server_error() {
                return Err(LauncherErrorPayload::network(format!(
                    "Server Minecraft Services sedang bermasalah (HTTP {}).",
                    mc_status
                )));
            }
            return Err(LauncherErrorPayload::auth_failed(format!(
                "Minecraft Services menolak login (HTTP {}).",
                mc_status
            )));
        }

        let mut mc_data: MinecraftLoginResponse = match serde_json::from_str(&mc_text) {
            Ok(data) => {
                mc_text.zeroize();
                data
            }
            Err(e) => {
                mc_text.zeroize();
                ms_refresh_token.zeroize();
                return Err(LauncherErrorPayload::auth_failed(format!(
                    "Format respons Minecraft Services tidak valid: {}",
                    e
                )));
            }
        };

        let mut bearer_header = format!("Bearer {}", mc_data.access_token);
        let profile_res = self
            .http
            .request(Method::GET, mc_profile_url)?
            .header("Authorization", &bearer_header)
            .send()
            .await
            .map_err(|e| {
                LauncherErrorPayload::network(format!("Gagal mengambil profil Minecraft: {}", e))
            });
        bearer_header.zeroize();
        let profile_res = match profile_res {
            Ok(r) => r,
            Err(e) => {
                mc_data.access_token.zeroize();
                ms_refresh_token.zeroize();
                return Err(e);
            }
        };

        let status = profile_res.status();
        let profile_text = profile_res.text().await.unwrap_or_default();
        if !status.is_success() {
            mc_data.access_token.zeroize();
            ms_refresh_token.zeroize();
            if status.as_u16() == 404 {
                return Err(LauncherErrorPayload::auth_failed(
                    "Akun Microsoft ini belum memiliki lisensi atau profil Minecraft Java Edition resmi.",
                ));
            }
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(LauncherErrorPayload::rate_limited(
                    "Terlalu banyak permintaan ke Minecraft profile API. Coba lagi sebentar.",
                ));
            }
            if status.is_server_error() {
                return Err(LauncherErrorPayload::network(format!(
                    "Server profil Minecraft sedang bermasalah (HTTP {}).",
                    status
                )));
            }
            return Err(LauncherErrorPayload::auth_failed(format!(
                "Gagal mengambil profil Minecraft (HTTP {}).",
                status
            )));
        }

        let profile_data: MinecraftProfileResponse = match serde_json::from_str(&profile_text) {
            Ok(parsed) => parsed,
            Err(e) => {
                mc_data.access_token.zeroize();
                ms_refresh_token.zeroize();
                return Err(LauncherErrorPayload::auth_failed(format!(
                    "Akun Minecraft tidak ditemukan atau belum memiliki lisensi Java Edition: {}",
                    e
                )));
            }
        };

        let formatted_uuid = match format_uuid(&profile_data.id) {
            Ok(u) => u,
            Err(e) => {
                mc_data.access_token.zeroize();
                ms_refresh_token.zeroize();
                return Err(e);
            }
        };
        let dedup_existing = if existing_account.is_some() {
            None
        } else {
            self.accounts
                .list()
                .into_iter()
                .find(|a| a.account_type == AccountType::Microsoft && a.uuid == formatted_uuid)
        };
        let matched_account = existing_account.or(dedup_existing.as_ref());
        let account_id = matched_account
            .map(|a| a.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let created_at = matched_account
            .map(|a| a.created_at.clone())
            .unwrap_or_else(|| Utc::now().to_rfc3339());
        let clamped_expires_secs = mc_data.expires_in.min(365 * 86_400) as i64;
        let expires_at = Utc::now() + chrono::Duration::seconds(clamped_expires_secs);

        let mut refresh_token_val = ms_refresh_token.take().unwrap_or_default();

        let secret_key = format!("tokens:{}", account_id);
        let tokens = AccountTokens {
            access_token: std::mem::take(&mut mc_data.access_token),
            refresh_token: refresh_token_val.clone(),
        };
        let mut secret_payload = serde_json::to_string(&tokens).unwrap_or_default();
        let save_secret_res = self.secrets.set(&secret_key, &secret_payload).await;
        secret_payload.zeroize();
        if let Err(e) = save_secret_res {
            refresh_token_val.zeroize();
            return Err(LauncherErrorPayload::auth_failed(format!(
                "Gagal menyimpan token ke SecretStore terenkripsi: {}",
                e.message
            )));
        }

        let active_skin = profile_data
            .skins
            .iter()
            .find(|s| s.state.as_deref() == Some("ACTIVE"))
            .or_else(|| profile_data.skins.first());
        let mut skin_url = active_skin.map(|s| s.url.clone());
        if let Some(ref mut url) = skin_url {
            if let Some(rest) = url.strip_prefix("http://") {
                *url = format!("https://{}", rest);
            }
        }
        let skin_variant = active_skin.and_then(|s| s.variant.as_ref().map(|v| v.to_lowercase()));

        let active_cape = profile_data
            .capes
            .iter()
            .find(|c| c.state.as_deref() == Some("ACTIVE"));
        let active_cape_id = active_cape.and_then(|c| c.id.clone());
        let mut cape_url = active_cape.map(|c| c.url.clone());
        if let Some(ref mut url) = cape_url {
            if let Some(rest) = url.strip_prefix("http://") {
                *url = format!("https://{}", rest);
            }
        }

        let owned_capes: Vec<launcher_types::AccountCape> = profile_data
            .capes
            .into_iter()
            .map(|c| {
                let url = if let Some(rest) = c.url.strip_prefix("http://") {
                    format!("https://{}", rest)
                } else {
                    c.url
                };
                launcher_types::AccountCape {
                    id: c.id.unwrap_or_default(),
                    state: c.state.unwrap_or_else(|| "INACTIVE".to_string()),
                    url,
                    alias: c.alias,
                }
            })
            .collect();

        if launcher_security::validate_instance_id(&account_id).is_ok() {
            self.cache_mojang_asset(&account_id, ".png", skin_url.as_deref())
                .await;
            self.cache_mojang_asset(&account_id, "_cape.png", cape_url.as_deref())
                .await;
        }

        refresh_token_val.zeroize();
        let account = Account {
            id: account_id,
            username: profile_data.name,
            uuid: formatted_uuid,
            account_type: AccountType::Microsoft,
            created_at,
            expires_at: Some(expires_at.to_rfc3339()),
            tokens: Some(tokens),
            xuid,
            skin_url,
            skin_variant,
            cape_url,
            active_cape_id,
            capes: owned_capes,
        };

        let mut account_for_disk = account.clone();
        account_for_disk.tokens = None;
        let accounts_store = self.accounts.clone();
        tokio::task::spawn_blocking(move || accounts_store.save_account(account_for_disk))
            .await
            .map_err(|e| {
                LauncherErrorPayload::internal(format!("Gagal menyimpan akun Microsoft: {}", e))
            })??;

        Ok(account)
    }

    pub async fn sign_out(&self, account_id: &str) -> Result<(), LauncherErrorPayload> {
        let secret_key = format!("tokens:{}", account_id);
        let _ = self.secrets.delete(&secret_key).await;
        let _ = self.accounts.remove(account_id);
        if let Ok(mut locks) = self.refresh_locks.lock() {
            locks.remove(account_id);
        }
        if let Ok(mut cooldowns) = self.skin_cooldowns.lock() {
            cooldowns.remove(account_id);
        }
        if launcher_security::validate_instance_id(account_id).is_ok() {
            let skins_dir = self.paths.root.join("skins");
            for suffix in [".png", "_cape.png"] {
                if let Ok(path) =
                    launcher_security::safe_subpath(&skins_dir, &format!("{account_id}{suffix}"))
                {
                    let _ = launcher_security::safe_remove_file_within(&skins_dir, &path);
                }
            }
        }
        Ok(())
    }

    async fn load_account_with_fresh_token(
        &self,
        account_id: &str,
    ) -> Result<(Account, String), LauncherErrorPayload> {
        let mut account = self
            .accounts
            .get(account_id)
            .ok_or_else(|| LauncherErrorPayload::not_found("Akun tidak ditemukan."))?;

        let secret_key = format!("tokens:{}", account.id);
        let mut secret_data = self.secrets.get(&secret_key).await.ok_or_else(|| {
            LauncherErrorPayload::auth_failed(
                "Token autentikasi tidak ditemukan. Silakan login ulang.",
            )
        })?;

        let parsed_tokens = serde_json::from_str::<AccountTokens>(&secret_data);
        secret_data.zeroize();
        let mut tokens = parsed_tokens.map_err(|e| {
            LauncherErrorPayload::auth_failed(format!("Gagal membaca token: {}", e))
        })?;

        let needs_refresh = !Self::is_expiry_still_valid(account.expires_at.as_deref());

        let access_token = if needs_refresh {
            tokens.access_token.zeroize();
            tokens.refresh_token.zeroize();
            let refreshed = self.refresh_session(&account).await?;
            account = refreshed;
            account
                .tokens
                .as_ref()
                .map(|t| t.access_token.clone())
                .ok_or_else(|| {
                    LauncherErrorPayload::auth_failed(
                        "Token akses tidak tersedia setelah pembaruan sesi.",
                    )
                })?
        } else {
            tokens.refresh_token.zeroize();
            std::mem::take(&mut tokens.access_token)
        };

        Ok((account, access_token))
    }

    async fn refresh_bearer_for_retry(
        &self,
        account: &mut Account,
    ) -> Result<String, LauncherErrorPayload> {
        let refreshed = self.force_refresh_session(account).await?;
        let next_tok = refreshed
            .tokens
            .as_ref()
            .map(|t| t.access_token.clone())
            .ok_or_else(|| {
                LauncherErrorPayload::auth_failed(
                    "Token akses tidak tersedia setelah pembaruan sesi.",
                )
            })?;
        *account = refreshed;
        Ok(next_tok)
    }

    fn upgrade_http_url(raw: &str) -> String {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("http://") {
            let host = rest.split(['/', ':', '?']).next().unwrap_or("");
            if host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost") {
                return trimmed.to_string();
            }
            format!("https://{}", rest)
        } else {
            trimmed.to_string()
        }
    }

    fn map_mojang_http_error(
        status: reqwest::StatusCode,
        context: &str,
        detail: Option<&str>,
    ) -> LauncherErrorPayload {
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return LauncherErrorPayload::rate_limited(format!(
                "Terlalu banyak permintaan ke {context} (HTTP 429). Coba lagi sebentar."
            ));
        }
        if status.is_server_error() {
            return LauncherErrorPayload::network(format!(
                "Server {context} sedang bermasalah (HTTP {}).",
                status
            ));
        }
        if let Some(msg) = detail {
            LauncherErrorPayload::auth_failed(msg.to_string())
        } else {
            LauncherErrorPayload::auth_failed(format!(
                "{context} menolak permintaan (HTTP {}).",
                status
            ))
        }
    }

    pub async fn sync_profile(&self, account_id: &str) -> Result<Account, LauncherErrorPayload> {
        let (mut account, mut access_token) =
            self.load_account_with_fresh_token(account_id).await?;

        let mut bearer = format!("Bearer {}", access_token);
        let req = self
            .http
            .request(Method::GET, MINECRAFT_PROFILE_URL)?
            .header("Authorization", &bearer);
        bearer.zeroize();
        let resp_res = req.send().await.map_err(|e| {
            LauncherErrorPayload::network(format!("Gagal menghubungi Minecraft profile API: {}", e))
        });
        let mut resp = match resp_res {
            Ok(r) => r,
            Err(e) => {
                access_token.zeroize();
                return Err(e);
            }
        };

        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            access_token.zeroize();
            access_token = self.refresh_bearer_for_retry(&mut account).await?;
            let mut retry_bearer = format!("Bearer {}", access_token);
            let retry_req = self
                .http
                .request(Method::GET, MINECRAFT_PROFILE_URL)?
                .header("Authorization", &retry_bearer);
            retry_bearer.zeroize();
            resp = match retry_req.send().await {
                Ok(r) => r,
                Err(e) => {
                    access_token.zeroize();
                    return Err(LauncherErrorPayload::network(format!(
                        "Gagal menghubungi Minecraft profile API: {}",
                        e
                    )));
                }
            };
        }
        access_token.zeroize();

        if !resp.status().is_success() {
            return Err(Self::map_mojang_http_error(
                resp.status(),
                "Minecraft profile API",
                None,
            ));
        }

        let profile_data: MinecraftProfileResponse = resp.json().await.map_err(|e| {
            LauncherErrorPayload::auth_failed(format!("Format profil Minecraft tidak valid: {}", e))
        })?;

        self.apply_minecraft_profile_to_account(&mut account, profile_data)
            .await?;

        Ok(account)
    }

    async fn apply_minecraft_profile_to_account(
        &self,
        account: &mut Account,
        profile_data: MinecraftProfileResponse,
    ) -> Result<(), LauncherErrorPayload> {
        let active_skin = profile_data
            .skins
            .iter()
            .find(|s| s.state.as_deref() == Some("ACTIVE"))
            .or_else(|| profile_data.skins.first());
        let mut skin_url = active_skin.map(|s| s.url.clone());
        if let Some(ref mut url) = skin_url {
            if let Some(rest) = url.strip_prefix("http://") {
                *url = format!("https://{}", rest);
            }
        }
        let skin_variant = active_skin.and_then(|s| s.variant.as_ref().map(|v| v.to_lowercase()));

        let active_cape = profile_data
            .capes
            .iter()
            .find(|c| c.state.as_deref() == Some("ACTIVE"));
        let active_cape_id = active_cape.and_then(|c| c.id.clone());
        let mut cape_url = active_cape.map(|c| c.url.clone());
        if let Some(ref mut url) = cape_url {
            if let Some(rest) = url.strip_prefix("http://") {
                *url = format!("https://{}", rest);
            }
        }

        let owned_capes: Vec<launcher_types::AccountCape> = profile_data
            .capes
            .into_iter()
            .map(|c| {
                let url = if let Some(rest) = c.url.strip_prefix("http://") {
                    format!("https://{}", rest)
                } else {
                    c.url
                };
                launcher_types::AccountCape {
                    id: c.id.unwrap_or_default(),
                    state: c.state.unwrap_or_else(|| "INACTIVE".to_string()),
                    url,
                    alias: c.alias,
                }
            })
            .collect();

        if launcher_security::validate_instance_id(&account.id).is_ok() {
            self.cache_mojang_asset(&account.id, ".png", skin_url.as_deref())
                .await;
            self.cache_mojang_asset(&account.id, "_cape.png", cape_url.as_deref())
                .await;
        }

        account.username = profile_data.name;
        account.skin_url = skin_url;
        account.skin_variant = skin_variant;
        account.cape_url = cape_url;
        account.active_cape_id = active_cape_id;
        account.capes = owned_capes;

        let mut account_for_disk = account.clone();
        account_for_disk.tokens = None;
        let accounts_store = self.accounts.clone();
        tokio::task::spawn_blocking(move || accounts_store.save_account(account_for_disk))
            .await
            .map_err(|e| {
                LauncherErrorPayload::internal(format!("Gagal menyimpan akun Microsoft: {}", e))
            })??;
        Ok(())
    }

    fn build_skin_upload_multipart_body(
        variant: &str,
        png_bytes: &[u8],
        boundary: &str,
    ) -> Vec<u8> {
        let mut body = Vec::with_capacity(png_bytes.len() + 256);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"variant\"\r\n\r\n{variant}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"skin.png\"\r\nContent-Type: image/png\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(png_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        body
    }

    fn format_mojang_skin_error(status: reqwest::StatusCode, raw_body: &str) -> String {
        let trimmed = raw_body.trim();
        let lower = trimmed.to_ascii_lowercase();
        let looks_like_html = trimmed.starts_with('<')
            || lower.contains("<!doctype")
            || lower.contains("<html")
            || lower.contains("<body");

        if status == reqwest::StatusCode::FORBIDDEN && lower.contains("request is blocked") {
            return "Permintaan diblokir sementara oleh firewall keamanan Mojang (403 Forbidden). Tunggu beberapa menit, hindari klik terlalu cepat, dan matikan VPN/proxy bila aktif.".to_string();
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return "Terlalu banyak permintaan pembaruan skin ke server Mojang (429 Too Many Requests). Tunggu sebentar lalu coba lagi.".to_string();
        }
        if looks_like_html || trimmed.is_empty() {
            return format!(
                "Gagal memperbarui skin di server Mojang (status {}). Silakan coba lagi beberapa saat.",
                status
            );
        }
        if trimmed.len() > 240 {
            let preview: String = trimmed.chars().take(240).collect();
            format!(
                "Gagal memperbarui skin di server Mojang (status {}): {}...",
                status, preview
            )
        } else {
            format!(
                "Gagal memperbarui skin di server Mojang (status {}): {}",
                status, trimmed
            )
        }
    }

    pub async fn upload_skin(
        &self,
        account_id: &str,
        variant: &str,
        skin: MicrosoftSkinSource<'_>,
    ) -> Result<Account, LauncherErrorPayload> {
        let norm_variant = match variant.trim().to_ascii_lowercase().as_str() {
            "slim" | "alex" => "slim",
            "classic" | "steve" => "classic",
            _ => {
                return Err(LauncherErrorPayload::invalid_input(
                    "Varian model lengan harus 'classic' atau 'slim'.",
                ));
            }
        };

        if let Some(remaining) = self.skin_cooldown_remaining(account_id) {
            return Err(LauncherErrorPayload::rate_limited(format!(
                "Tunggu {} detik sebelum mengubah skin lagi agar tidak diblokir server Mojang.",
                remaining.as_secs() + 1
            )));
        }

        const MAX_PNG_BYTES: usize = 2 * 1024 * 1024;
        let resolved_png_bytes: Vec<u8> = match skin {
            MicrosoftSkinSource::PngBytes(bytes) => {
                if bytes.is_empty()
                    || bytes.len() > MAX_PNG_BYTES
                    || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                {
                    return Err(LauncherErrorPayload::invalid_input(
                        "File skin harus berupa gambar PNG yang valid (maksimal 2 MB).",
                    ));
                }
                bytes.to_vec()
            }
            MicrosoftSkinSource::Url(url) => {
                let upgraded_url = Self::upgrade_http_url(url);
                let res = self.http.get(&upgraded_url).await.map_err(|e| {
                    LauncherErrorPayload::network(format!(
                        "Gagal mengunduh gambar skin sebelum diunggah ke Mojang: {}",
                        e
                    ))
                })?;
                if !res.status().is_success() {
                    return Err(LauncherErrorPayload::network(format!(
                        "Gagal mengunduh gambar skin (status {}) sebelum diunggah ke Mojang.",
                        res.status()
                    )));
                }
                if res
                    .content_length()
                    .is_some_and(|len| len > MAX_PNG_BYTES as u64)
                {
                    return Err(LauncherErrorPayload::invalid_input(
                        "Ukuran gambar skin melebihi batas 2 MB.",
                    ));
                }
                let downloaded = res.bytes().await.map_err(|e| {
                    LauncherErrorPayload::network(format!("Gagal membaca data gambar skin: {}", e))
                })?;
                if downloaded.is_empty()
                    || downloaded.len() > MAX_PNG_BYTES
                    || !downloaded.starts_with(b"\x89PNG\r\n\x1a\n")
                {
                    return Err(LauncherErrorPayload::invalid_input(
                        "URL skin tidak mengembalikan berkas PNG yang valid.",
                    ));
                }
                downloaded.to_vec()
            }
        };

        let (mut account, mut access_token) =
            self.load_account_with_fresh_token(account_id).await?;

        self.set_skin_cooldown(account_id, SKIN_UPLOAD_MIN_INTERVAL);

        let send_request = |bearer: &str| -> Result<reqwest::RequestBuilder, LauncherErrorPayload> {
            let boundary = format!("----MSELauncherSkin{}", uuid::Uuid::new_v4().simple());
            let body = Self::build_skin_upload_multipart_body(
                norm_variant,
                &resolved_png_bytes,
                &boundary,
            );
            let mut auth_header = format!("Bearer {}", bearer);
            let req = self
                .http
                .request(Method::POST, MINECRAFT_SKINS_URL)?
                .header("Authorization", &auth_header)
                .header("Accept", "application/json")
                .header(
                    "Content-Type",
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(body);
            auth_header.zeroize();
            Ok(req)
        };

        let mut resp = match send_request(&access_token)?.send().await {
            Ok(r) => r,
            Err(e) => {
                access_token.zeroize();
                return Err(LauncherErrorPayload::network(format!(
                    "Gagal menghubungi Mojang skin API: {}",
                    e
                )));
            }
        };

        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            access_token.zeroize();
            access_token = self.refresh_bearer_for_retry(&mut account).await?;
            resp = match send_request(&access_token)?.send().await {
                Ok(r) => r,
                Err(e) => {
                    access_token.zeroize();
                    return Err(LauncherErrorPayload::network(format!(
                        "Gagal menghubungi Mojang skin API: {}",
                        e
                    )));
                }
            };
        }
        access_token.zeroize();

        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            if status == reqwest::StatusCode::FORBIDDEN
                || status == reqwest::StatusCode::TOO_MANY_REQUESTS
            {
                self.set_skin_cooldown(account_id, SKIN_UPLOAD_BLOCKED_COOLDOWN);
            }
            let msg = Self::format_mojang_skin_error(status, &detail);
            return Err(Self::map_mojang_http_error(
                status,
                "Mojang skin API",
                Some(&msg),
            ));
        }

        let text = resp.text().await.unwrap_or_default();
        if let Ok(profile_data) = serde_json::from_str::<MinecraftProfileResponse>(&text) {
            self.apply_minecraft_profile_to_account(&mut account, profile_data)
                .await?;
            Ok(account)
        } else {
            self.sync_profile(&account.id).await
        }
    }

    pub async fn set_active_cape(
        &self,
        account_id: &str,
        cape_id: Option<&str>,
    ) -> Result<Account, LauncherErrorPayload> {
        let (mut account, mut access_token) =
            self.load_account_with_fresh_token(account_id).await?;

        launcher_security::validate_instance_id(&account.id)?;
        let skins_dir = self.paths.root.join("skins");
        launcher_security::ensure_dir_within(&self.paths.root, &skins_dir, true)?;
        let target_cape =
            launcher_security::safe_subpath(&skins_dir, &format!("{}_cape.png", account.id))?;

        let api_url = "https://api.minecraftservices.com/minecraft/profile/capes/active";
        if let Some(cid) = cape_id {
            let req_body = serde_json::json!({ "capeId": cid });
            let mut auth_header = format!("Bearer {}", access_token);
            let req = self
                .http
                .request(Method::PUT, api_url)?
                .header("Authorization", &auth_header)
                .json(&req_body);
            auth_header.zeroize();
            let mut resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    access_token.zeroize();
                    return Err(LauncherErrorPayload::network(format!(
                        "Gagal menghubungi Mojang cape API: {}",
                        e
                    )));
                }
            };

            if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                access_token.zeroize();
                access_token = self.refresh_bearer_for_retry(&mut account).await?;
                let mut retry_header = format!("Bearer {}", access_token);
                let retry_req = self
                    .http
                    .request(Method::PUT, api_url)?
                    .header("Authorization", &retry_header)
                    .json(&req_body);
                retry_header.zeroize();
                resp = match retry_req.send().await {
                    Ok(r) => r,
                    Err(e) => {
                        access_token.zeroize();
                        return Err(LauncherErrorPayload::network(format!(
                            "Gagal menghubungi Mojang cape API: {}",
                            e
                        )));
                    }
                };
            }
            access_token.zeroize();

            if !resp.status().is_success() {
                return Err(Self::map_mojang_http_error(
                    resp.status(),
                    "Mojang cape API",
                    None,
                ));
            }

            let text = resp.text().await.unwrap_or_default();
            if let Ok(profile_data) = serde_json::from_str::<MinecraftProfileResponse>(&text) {
                self.apply_minecraft_profile_to_account(&mut account, profile_data)
                    .await?;
                return Ok(account);
            }

            let mut matching_url: Option<String> = None;
            for c in &mut account.capes {
                if c.id == cid {
                    c.state = "ACTIVE".to_string();
                    matching_url = Some(c.url.clone());
                } else {
                    c.state = "INACTIVE".to_string();
                }
            }

            account.active_cape_id = Some(cid.to_string());
            account.cape_url = matching_url.clone();

            if let Some(url) = matching_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let normalized_url = Self::upgrade_http_url(url);
                self.cache_mojang_asset(&account.id, "_cape.png", Some(&normalized_url))
                    .await;
            } else {
                self.cache_mojang_asset(&account.id, "_cape.png", None)
                    .await;
            }
        } else {
            let mut auth_header = format!("Bearer {}", access_token);
            let req = self
                .http
                .request(Method::DELETE, api_url)?
                .header("Authorization", &auth_header);
            auth_header.zeroize();
            let mut resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    access_token.zeroize();
                    return Err(LauncherErrorPayload::network(format!(
                        "Gagal menghubungi Mojang cape API: {}",
                        e
                    )));
                }
            };

            if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                access_token.zeroize();
                access_token = self.refresh_bearer_for_retry(&mut account).await?;
                let mut retry_header = format!("Bearer {}", access_token);
                let retry_req = self
                    .http
                    .request(Method::DELETE, api_url)?
                    .header("Authorization", &retry_header);
                retry_header.zeroize();
                resp = match retry_req.send().await {
                    Ok(r) => r,
                    Err(e) => {
                        access_token.zeroize();
                        return Err(LauncherErrorPayload::network(format!(
                            "Gagal menghubungi Mojang cape API: {}",
                            e
                        )));
                    }
                };
            }
            access_token.zeroize();

            if !resp.status().is_success() {
                return Err(Self::map_mojang_http_error(
                    resp.status(),
                    "Mojang cape API",
                    None,
                ));
            }

            let text = resp.text().await.unwrap_or_default();
            if let Ok(profile_data) = serde_json::from_str::<MinecraftProfileResponse>(&text) {
                self.apply_minecraft_profile_to_account(&mut account, profile_data)
                    .await?;
                return Ok(account);
            }

            for c in &mut account.capes {
                c.state = "INACTIVE".to_string();
            }
            account.active_cape_id = None;
            account.cape_url = None;
            let _ = launcher_security::safe_remove_file_within(&skins_dir, &target_cape);
        }

        let mut account_for_disk = account.clone();
        account_for_disk.tokens = None;
        let accounts_store = self.accounts.clone();
        tokio::task::spawn_blocking(move || accounts_store.save_account(account_for_disk))
            .await
            .map_err(|e| {
                LauncherErrorPayload::internal(format!("Gagal menyimpan akun: {}", e))
            })??;

        Ok(account)
    }

    async fn cache_mojang_asset(&self, account_id: &str, suffix: &str, url_opt: Option<&str>) {
        const MAX_TEXTURE_BYTES: usize = 2 * 1024 * 1024;

        let skins_dir = self.paths.root.join("skins");
        let file_name = format!("{account_id}{suffix}");
        let Ok(target_path) = launcher_security::safe_subpath(&skins_dir, &file_name) else {
            return;
        };

        let downloaded_bytes: Option<Vec<u8>> = if let Some(url) = url_opt {
            if let Ok(res) = self.http.get(url).await {
                if res.status().is_success()
                    && res
                        .content_length()
                        .is_none_or(|len| len <= MAX_TEXTURE_BYTES as u64)
                {
                    if let Ok(bytes) = res.bytes().await {
                        if bytes.len() <= MAX_TEXTURE_BYTES
                            && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                        {
                            Some(bytes.to_vec())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let root = self.paths.root.clone();
        let should_remove = url_opt.is_none() || downloaded_bytes.is_none();
        let _ = tokio::task::spawn_blocking(move || {
            if launcher_security::ensure_dir_within(&root, &skins_dir, true).is_err() {
                return;
            }
            if launcher_security::ensure_descendants_no_symlink(&skins_dir, &target_path).is_err() {
                return;
            }
            if let Some(bytes) = downloaded_bytes {
                let tmp = skins_dir.join(format!(".asset.tmp-{}", uuid::Uuid::new_v4().simple()));
                if let Ok(mut file) = launcher_security::safe_create_new_file(&tmp, false) {
                    use std::io::Write;
                    if file.write_all(&bytes).is_ok() {
                        drop(file);
                        let _ = std::fs::rename(&tmp, &target_path);
                    } else {
                        drop(file);
                        let _ = std::fs::remove_file(&tmp);
                    }
                }
            } else if should_remove && std::fs::symlink_metadata(&target_path).is_ok() {
                let _ = launcher_security::safe_remove_file_within(&skins_dir, &target_path);
            }
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[tokio::test]
    async fn test_n15_exchange_and_save_propagates_save_account_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());

        let handle = std::thread::spawn(move || {
            for _ in 0..5 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let req = String::from_utf8_lossy(&buf);
                    let body = if req.contains("POST /xbox") || req.contains("POST /xsts") {
                        r#"{"Token":"tkn","DisplayClaims":{"xui":[{"uhs":"u1","xid":"x1"}]}}"#
                    } else if req.contains("POST /mc-login") {
                        r#"{"access_token":"mc-access","expires_in":3600}"#
                    } else if req.contains("GET /mc-profile") {
                        r#"{"id":"5627dd98e6be3c21b8a8e92344183641","name":"Steve","skins":[],"capes":[]}"#
                    } else {
                        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                        break;
                    };
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                }
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let accounts = AccountsStore::new(paths.clone());
        let secrets = SecretStore::new(paths.secrets_file.clone());
        let _ = std::fs::remove_file(&paths.accounts_file);
        std::fs::create_dir_all(&paths.accounts_file).unwrap();

        let service = MicrosoftAuthService::new_loopback_test(paths, accounts, secrets);
        let err = service
            .exchange_and_save_with_urls(
                "ms-access".to_string(),
                Some("ms-refresh".to_string()),
                None,
                (
                    &format!("{}/xbox", base),
                    &format!("{}/xsts", base),
                    &format!("{}/mc-login", base),
                    &format!("{}/mc-profile", base),
                ),
            )
            .await
            .expect_err(
                "exchange_and_save must propagate save_account failure instead of returning Ok",
            );
        assert_eq!(err.code, launcher_types::ErrorCode::Internal);

        let _ = HttpClient::new_loopback_test()
            .get(&format!("{}/__shutdown", base))
            .await;
        let _ = handle.join();
    }

    #[tokio::test]
    async fn test_h10_relogin_deduplicates_uuid_and_clears_inactive_cape() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());

        let _handle = std::thread::spawn(move || {
            for _ in 0..8 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let req = String::from_utf8_lossy(&buf);
                    let body = if req.contains("POST /xbox") || req.contains("POST /xsts") {
                        r#"{"Token":"tkn","DisplayClaims":{"xui":[{"uhs":"u1","xid":"x1"}]}}"#
                    } else if req.contains("POST /mc-login") {
                        r#"{"access_token":"mc-access","expires_in":3600}"#
                    } else if req.contains("GET /mc-profile") {
                        r#"{"id":"5627dd98e6be3c21b8a8e92344183641","name":"Steve","skins":[],"capes":[{"id":"c1","state":"INACTIVE","url":"https://textures.minecraft.net/cape.png"}]}"#
                    } else {
                        break;
                    };
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                }
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let accounts = AccountsStore::new(paths.clone());
        let secrets = SecretStore::new(paths.secrets_file.clone());
        let service =
            MicrosoftAuthService::new_loopback_test(paths.clone(), accounts.clone(), secrets);

        let first = service
            .exchange_and_save_with_urls(
                "ms-access".to_string(),
                Some("ms-refresh".to_string()),
                None,
                (
                    &format!("{}/xbox", base),
                    &format!("{}/xsts", base),
                    &format!("{}/mc-login", base),
                    &format!("{}/mc-profile", base),
                ),
            )
            .await
            .unwrap();
        assert!(first.active_cape_id.is_none());
        assert!(first.cape_url.is_none());

        let stale_cape = paths
            .root
            .join("skins")
            .join(format!("{}_cape.png", first.id));
        std::fs::create_dir_all(stale_cape.parent().unwrap()).unwrap();
        std::fs::write(&stale_cape, b"stale").unwrap();

        let second = service
            .exchange_and_save_with_urls(
                "ms-access-2".to_string(),
                Some("ms-refresh-2".to_string()),
                None,
                (
                    &format!("{}/xbox", base),
                    &format!("{}/xsts", base),
                    &format!("{}/mc-login", base),
                    &format!("{}/mc-profile", base),
                ),
            )
            .await
            .unwrap();
        assert_eq!(second.id, first.id);
        assert_eq!(accounts.list().len(), 1);
        assert!(!stale_cape.exists());
    }

    #[tokio::test]
    async fn test_h10_expiry_missing_or_corrupt_triggers_refresh_and_cancel_aborts_login() {
        assert!(!MicrosoftAuthService::is_expiry_still_valid(None));
        assert!(!MicrosoftAuthService::is_expiry_still_valid(Some(
            "not-a-date"
        )));

        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let accounts = AccountsStore::new(paths.clone());
        let secrets = SecretStore::new(paths.secrets_file.clone());
        let service = MicrosoftAuthService::new_loopback_test(paths, accounts, secrets);
        let cancel = Arc::new(AtomicBool::new(true));
        let err = service
            .complete_login_with_cancel(
                DeviceCodeInfo {
                    device_code: "dev".to_string(),
                    user_code: "USER".to_string(),
                    verification_uri: "https://microsoft.com/link".to_string(),
                    expires_in: u64::MAX,
                    interval: 5,
                },
                Some(cancel),
            )
            .await
            .expect_err("Cancelled login must return Cancelled immediately");
        assert_eq!(err.code, launcher_types::ErrorCode::Cancelled);
    }

    #[test]
    fn test_build_skin_upload_multipart_body() {
        let png = b"\x89PNG\r\n\x1a\nPNGDATA";
        let body = MicrosoftAuthService::build_skin_upload_multipart_body("slim", png, "BOUND123");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains(
            "--BOUND123\r\nContent-Disposition: form-data; name=\"variant\"\r\n\r\nslim\r\n"
        ));
        assert!(text
            .contains("name=\"file\"; filename=\"skin.png\"\r\nContent-Type: image/png\r\n\r\n"));
        assert!(body.windows(png.len()).any(|w| w == png));
        assert!(text.ends_with("--BOUND123--\r\n"));
    }

    #[test]
    fn test_skin_cooldown_blocks_until_expiry_and_keeps_longest() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let accounts = AccountsStore::new(paths.clone());
        let secrets = SecretStore::new(paths.secrets_file.clone());
        let service = MicrosoftAuthService::new_loopback_test(paths, accounts, secrets);

        assert!(service.skin_cooldown_remaining("acc").is_none());
        service.set_skin_cooldown("acc", Duration::from_secs(90));
        service.set_skin_cooldown("acc", Duration::from_secs(8));
        let remaining = service.skin_cooldown_remaining("acc").unwrap();
        assert!(remaining > Duration::from_secs(60));
        assert!(service.skin_cooldown_remaining("other").is_none());
    }

    #[test]
    fn test_format_mojang_skin_error_strips_waf_html() {
        let html = "<!DOCTYPE html><html><head><title>Service unavailable</title></head><body><h2>The request is blocked.</h2></body></html>";
        let msg =
            MicrosoftAuthService::format_mojang_skin_error(reqwest::StatusCode::FORBIDDEN, html);
        assert!(!msg.contains("<html"));
        assert!(!msg.contains("<!DOCTYPE"));
        assert!(msg.contains("403 Forbidden"));
    }

    #[test]
    fn test_upgrade_http_url_and_mojang_error_mapping() {
        assert_eq!(
            MicrosoftAuthService::upgrade_http_url("http://textures.minecraft.net/texture/abc"),
            "https://textures.minecraft.net/texture/abc"
        );
        assert_eq!(
            MicrosoftAuthService::upgrade_http_url("http://127.0.0.1:8080/skin.png"),
            "http://127.0.0.1:8080/skin.png"
        );
        assert_eq!(
            MicrosoftAuthService::map_mojang_http_error(
                reqwest::StatusCode::TOO_MANY_REQUESTS,
                "Mojang skin API",
                Some("rate limited")
            )
            .code,
            launcher_types::ErrorCode::RateLimited
        );
        assert_eq!(
            MicrosoftAuthService::map_mojang_http_error(
                reqwest::StatusCode::SERVICE_UNAVAILABLE,
                "Mojang profile API",
                None
            )
            .code,
            launcher_types::ErrorCode::Network
        );
        assert_eq!(
            MicrosoftAuthService::map_mojang_http_error(
                reqwest::StatusCode::FORBIDDEN,
                "Mojang skin API",
                Some("blocked")
            )
            .code,
            launcher_types::ErrorCode::AuthFailed
        );
    }

    #[tokio::test]
    async fn test_exchange_and_save_maps_5xx_to_network_and_429_to_rate_limited() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());

        let handle = std::thread::spawn(move || {
            for i in 0..3 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf);
                    let req = String::from_utf8_lossy(&buf);
                    if req.contains("/__shutdown") {
                        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                        break;
                    }
                    let resp = if i == 0 {
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice()
                    } else {
                        b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice()
                    };
                    let _ = stream.write_all(resp);
                }
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let accounts = AccountsStore::new(paths.clone());
        let secrets = SecretStore::new(paths.secrets_file.clone());
        let service = MicrosoftAuthService::new_loopback_test(paths, accounts, secrets);

        let err_503 = service
            .exchange_and_save_with_urls(
                "ms-access".to_string(),
                Some("ms-refresh".to_string()),
                None,
                (
                    &format!("{}/xbox", base),
                    &format!("{}/xsts", base),
                    &format!("{}/mc-login", base),
                    &format!("{}/mc-profile", base),
                ),
            )
            .await
            .unwrap_err();
        assert_eq!(err_503.code, launcher_types::ErrorCode::Network);

        let err_429 = service
            .exchange_and_save_with_urls(
                "ms-access".to_string(),
                Some("ms-refresh".to_string()),
                None,
                (
                    &format!("{}/xbox", base),
                    &format!("{}/xsts", base),
                    &format!("{}/mc-login", base),
                    &format!("{}/mc-profile", base),
                ),
            )
            .await
            .unwrap_err();
        assert_eq!(err_429.code, launcher_types::ErrorCode::RateLimited);

        let _ = HttpClient::new_loopback_test()
            .get(&format!("{}/__shutdown", base))
            .await;
        let _ = handle.join();
    }

    #[tokio::test]
    async fn test_sign_out_cleans_cached_skins_and_cooldowns() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = DataPaths::new(tmp.path());
        let accounts = AccountsStore::new(paths.clone());
        let secrets = SecretStore::new(paths.secrets_file.clone());
        let service = MicrosoftAuthService::new_loopback_test(paths.clone(), accounts, secrets);

        let skins_dir = paths.root.join("skins");
        std::fs::create_dir_all(&skins_dir).unwrap();
        let skin_file = skins_dir.join("acc-1.png");
        let cape_file = skins_dir.join("acc-1_cape.png");
        std::fs::write(&skin_file, b"skin").unwrap();
        std::fs::write(&cape_file, b"cape").unwrap();
        service.set_skin_cooldown("acc-1", Duration::from_secs(30));

        service.sign_out("acc-1").await.unwrap();
        assert!(!skin_file.exists());
        assert!(!cape_file.exists());
        assert!(service.skin_cooldown_remaining("acc-1").is_none());
    }
}
