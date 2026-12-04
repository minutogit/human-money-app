// src-tauri/src/services/update_service.rs
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::Manager;
use tauri_plugin_opener::OpenerExt;

use crate::models::FrontendError;
use crate::services::fs_helpers::{read_regular_file_bounded, write_file_atomic};
use crate::services::release_keys::{
    ACTIVE_RELEASE_KEY_ID, ACTIVE_RELEASE_PUBKEY_HEX, BACKUP_RELEASE_KEY_ID,
    BACKUP_RELEASE_PUBKEY_HEX,
};
use crate::sync_client::ssrf::apply_platform_tls;
use crate::AppState;

pub const DIST_CHANNEL: &str = match option_env!("HUMOCO_DIST_CHANNEL") {
    Some(v) if !v.is_empty() => v,
    _ => "dev",
};

const DEFAULT_MANIFEST_URL: &str = match option_env!("HUMOCO_UPDATE_MANIFEST_URL") {
    Some(v) if !v.is_empty() => v,
    _ => "https://github.com/minutogit/human-money-app/releases/latest/download/humoco-release-manifest.json",
};

const FALLBACK_MANIFEST_URLS: &[&str] = &["https://manifest.menschlich-miteinander.org"];

pub const EMERGENCY_STARTER_SYNC_URLS: &[&str] = &["https://sync.menschlich-miteinander.org"];
pub const MAX_STARTER_SYNC_LIST_URLS: usize = 20;

const MANIFEST_DOMAIN_PREFIX: &[u8] = b"HUMOCO-RELEASE-MANIFEST-V1\n";
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_INSTALLER_BYTES: u64 = 150 * 1024 * 1024;
const MANIFEST_SCHEMA_VERSION: u32 = 1;
const AUTO_CHECK_INTERVAL_SECS: u64 = 7 * 24 * 60 * 60;
const UPDATE_HTTP_USER_AGENT: &str = "humoco-update-check";
const UPDATE_STATE_FILE: &str = "update_state.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseManifestEnvelope {
    pub payload_b64: String,
    pub key_id: String,
    pub sig: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseArtifactSpec {
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
    pub filename: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseAppSection {
    pub version: String,
    #[serde(default)]
    pub security: bool,
    #[serde(default)]
    pub min_safe_version: Option<String>,
    #[serde(default)]
    pub requires_backup_notice: bool,
    #[serde(default)]
    pub notes_i18n: BTreeMap<String, String>,
    pub release_url: String,
    #[serde(default)]
    pub artifacts: BTreeMap<String, ReleaseArtifactSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseSyncSection {
    pub latest_version: String,
    pub min_protocol_version: u32,
    #[serde(default)]
    pub security: bool,
    pub php_zip_url: String,
    pub php_zip_sha256: String,
    pub release_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseManifestPayload {
    pub schema_version: u32,
    pub manifest_seq: u64,
    pub published_at: String,
    pub app: ReleaseAppSection,
    pub sync: ReleaseSyncSection,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starter_sync_urls: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    pub last_seen_manifest_seq: u64,
    pub last_checked_at: Option<u64>,
    pub auto_check_opt_in: bool,
    pub last_verified_payload: Option<ReleaseManifestPayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendUpdateSettingsDto {
    pub auto_check_opt_in: bool,
    pub last_checked_at: Option<u64>,
    pub dist_channel: String,
    pub can_download_installer: bool,
    pub sync_latest_version: Option<String>,
    pub sync_release_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendUpdateStatusDto {
    pub checked: bool,
    pub current_version: String,
    pub update_available: bool,
    pub latest_version: Option<String>,
    pub security: bool,
    pub requires_backup_notice: bool,
    pub notes_i18n: BTreeMap<String, String>,
    pub dist_channel: String,
    pub can_download_installer: bool,
    pub has_matching_artifact: bool,
    pub artifact_filename: Option<String>,
    pub artifact_bytes: Option<u64>,
    pub release_url: Option<String>,
    pub sync_latest_version: Option<String>,
    pub sync_release_url: Option<String>,
    pub last_checked_at: Option<u64>,
    pub auto_check_opt_in: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendUpdateDownloadResultDto {
    pub saved_path: String,
    pub sha256: String,
    pub bytes: u64,
    pub opened_installer: bool,
    pub saved_to_downloads_only: bool,
    pub dist_channel: String,
}

struct TempFileCleanupGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileCleanupGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileCleanupGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn can_download_installer(channel: &str) -> bool {
    matches!(channel, "nsis" | "dmg" | "appimage" | "apk")
}

pub fn artifact_key_for_platform(channel: &str, arch: &str) -> Option<&'static str> {
    match (channel, arch) {
        ("nsis", "x86_64") => Some("windows-x86_64-nsis"),
        ("dmg", "x86_64" | "aarch64") => Some("darwin-universal-dmg"),
        ("appimage", "x86_64") => Some("linux-x86_64-appimage"),
        ("apk", _) => Some("android-universal-apk"),
        _ => None,
    }
}

pub fn current_artifact_key(channel: &str) -> Option<&'static str> {
    artifact_key_for_platform(channel, std::env::consts::ARCH)
}

pub fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let without_build = trimmed.split('+').next().unwrap_or("");
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, !p.is_empty()),
        None => (without_build, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, pre))
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let Some((lmaj, lmin, lpat, lpre)) = parse_semver_tuple(latest) else {
        return false;
    };
    let Some((cmaj, cmin, cpat, cpre)) = parse_semver_tuple(current) else {
        return false;
    };
    match (lmaj, lmin, lpat).cmp(&(cmaj, cmin, cpat)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => cpre && !lpre,
    }
}

fn decode_ed25519_pubkey(hex_str: &str) -> Result<VerifyingKey, FrontendError> {
    let raw = hex::decode(hex_str).map_err(|e| {
        FrontendError::with_code(
            "error.update.invalidManifest",
            format!("Invalid release verifying key hex: {e}"),
        )
    })?;
    let bytes: [u8; 32] = raw.try_into().map_err(|_| {
        FrontendError::with_code(
            "error.update.invalidManifest",
            "Release verifying key must be 32 bytes.",
        )
    })?;
    VerifyingKey::from_bytes(&bytes).map_err(|e| {
        FrontendError::with_code(
            "error.update.invalidManifest",
            format!("Malformed Ed25519 release verifying key: {e}"),
        )
    })
}

pub fn parse_and_verify_manifest_envelope(
    raw_bytes: &[u8],
    active_pubkey_hex: &str,
    backup_pubkey_hex: &str,
) -> Result<ReleaseManifestPayload, FrontendError> {
    if raw_bytes.len() > MAX_MANIFEST_BYTES {
        return Err(FrontendError::with_code(
            "error.update.invalidManifest",
            format!(
                "Release manifest exceeds maximum size of {} bytes.",
                MAX_MANIFEST_BYTES
            ),
        ));
    }

    let envelope: ReleaseManifestEnvelope = serde_json::from_slice(raw_bytes).map_err(|e| {
        FrontendError::with_code(
            "error.update.invalidManifest",
            format!("Invalid release manifest envelope JSON: {e}"),
        )
    })?;

    let expected_key_hex = match envelope.key_id.as_str() {
        ACTIVE_RELEASE_KEY_ID => active_pubkey_hex,
        BACKUP_RELEASE_KEY_ID => backup_pubkey_hex,
        other => {
            return Err(FrontendError::with_code(
                "error.update.invalidSignature",
                format!("Unknown release manifest key_id '{other}'."),
            ));
        }
    };

    let verifying_key = decode_ed25519_pubkey(expected_key_hex)?;
    let sig_raw = hex::decode(envelope.sig.trim()).map_err(|e| {
        FrontendError::with_code(
            "error.update.invalidSignature",
            format!("Invalid release manifest signature hex: {e}"),
        )
    })?;
    let sig_bytes: [u8; 64] = sig_raw.try_into().map_err(|_| {
        FrontendError::with_code(
            "error.update.invalidSignature",
            "Release manifest signature must be 64 bytes.",
        )
    })?;
    let signature = Signature::from_bytes(&sig_bytes);

    let payload_bytes = base64::engine::general_purpose::STANDARD
        .decode(envelope.payload_b64.trim())
        .map_err(|e| {
            FrontendError::with_code(
                "error.update.invalidManifest",
                format!("Invalid base64 payload_b64 in release manifest: {e}"),
            )
        })?;
    if payload_bytes.len() > MAX_MANIFEST_BYTES {
        return Err(FrontendError::with_code(
            "error.update.invalidManifest",
            "Decoded release manifest payload exceeds size limit.",
        ));
    }

    let mut signed_msg = Vec::with_capacity(MANIFEST_DOMAIN_PREFIX.len() + payload_bytes.len());
    signed_msg.extend_from_slice(MANIFEST_DOMAIN_PREFIX);
    signed_msg.extend_from_slice(&payload_bytes);

    verifying_key.verify(&signed_msg, &signature).map_err(|_| {
        FrontendError::with_code(
            "error.update.invalidSignature",
            "Release manifest signature verification failed.",
        )
    })?;

    let payload: ReleaseManifestPayload = serde_json::from_slice(&payload_bytes).map_err(|e| {
        FrontendError::with_code(
            "error.update.invalidManifest",
            format!("Invalid release manifest payload JSON: {e}"),
        )
    })?;

    if payload.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(FrontendError::with_code(
            "error.update.invalidManifest",
            format!(
                "Unsupported release manifest schema_version {} (supported: {}).",
                payload.schema_version, MANIFEST_SCHEMA_VERSION
            ),
        ));
    }

    Ok(payload)
}

pub fn verify_manifest_sequence(
    payload: &ReleaseManifestPayload,
    last_seen_seq: u64,
) -> Result<(), FrontendError> {
    if payload.manifest_seq < last_seen_seq {
        return Err(FrontendError::with_code(
            "error.update.replayDetected",
            format!(
                "Release manifest sequence rollback rejected (received {}, last seen {}).",
                payload.manifest_seq, last_seen_seq
            ),
        ));
    }
    Ok(())
}

pub fn load_update_state_in_dir(config_dir: &Path) -> Result<UpdateState, FrontendError> {
    let path = config_dir.join(UPDATE_STATE_FILE);
    if !path.exists() {
        return Ok(UpdateState::default());
    }
    match read_regular_file_bounded(&path, MAX_MANIFEST_BYTES * 2) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
            FrontendError::with_code(
                "error.update.stateReadFailed",
                format!("Failed to parse {}: {e}", UPDATE_STATE_FILE),
            )
        }),
        Err(err) => Err(FrontendError::with_code(
            "error.update.stateReadFailed",
            format!("Failed to read {}: {}", UPDATE_STATE_FILE, err.message),
        )),
    }
}

pub fn save_update_state_in_dir(
    config_dir: &Path,
    state: &UpdateState,
) -> Result<(), FrontendError> {
    fs::create_dir_all(config_dir).map_err(|e| {
        FrontendError::with_code(
            "error.update.stateWriteFailed",
            format!("Failed to create config directory for update state: {e}"),
        )
    })?;
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| {
        FrontendError::with_code(
            "error.update.stateWriteFailed",
            format!("Failed to serialize update state: {e}"),
        )
    })?;
    write_file_atomic(&config_dir.join(UPDATE_STATE_FILE), &bytes)
}

pub fn is_json_list_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Ok(parsed) = reqwest::Url::parse(trimmed) {
        return parsed.path().to_ascii_lowercase().ends_with(".json");
    }
    trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .ends_with(".json")
}

/// Filters and canonicalizes HTTPS sync endpoint URLs from a signed manifest / public starter list.
/// Rejects empty, non-HTTPS, whitespace/control-character, private/loopback SSRF hosts, or
/// recursive `.json` list URLs, deduplicates while preserving order, and caps at
/// `MAX_STARTER_SYNC_LIST_URLS`.
pub fn validate_https_sync_list_urls(raw_urls: &[String]) -> Vec<String> {
    filter_sync_list_urls(raw_urls, true)
}

/// Client-side list validator allowing debug/test loopback URLs while still rejecting
/// private LAN/link-local hosts, recursive `.json` URLs, and invalid sync endpoints.
pub fn validate_sync_list_urls_for_client(raw_urls: &[String]) -> Vec<String> {
    filter_sync_list_urls(raw_urls, false)
}

fn filter_sync_list_urls(raw_urls: &[String], strict_https_public: bool) -> Vec<String> {
    let ssrf_check = |url: &str| {
        if strict_https_public {
            crate::sync_client::validate_sync_url_strict(url, false)
        } else {
            crate::sync_client::validate_sync_url(url)
        }
    };
    let mut out = Vec::new();
    for raw in raw_urls {
        let trimmed = raw.trim();
        if is_json_list_url(trimmed) || ssrf_check(trimmed).is_err() {
            continue;
        }
        let Ok(canonical) = humoco_market::canonicalize_write_url(trimmed) else {
            continue;
        };
        if ssrf_check(&canonical).is_err() {
            continue;
        }
        if !out.contains(&canonical) {
            out.push(canonical);
            if out.len() >= MAX_STARTER_SYNC_LIST_URLS {
                break;
            }
        }
    }
    out
}

pub fn parse_and_verify_manifest_envelope_default(
    raw_bytes: &[u8],
) -> Result<ReleaseManifestPayload, FrontendError> {
    parse_and_verify_manifest_envelope(
        raw_bytes,
        ACTIVE_RELEASE_PUBKEY_HEX,
        BACKUP_RELEASE_PUBKEY_HEX,
    )
}

/// Explicitly user-triggered starter-sync discovery via the signed release manifest
/// (`DEFAULT_MANIFEST_URL` + `FALLBACK_MANIFEST_URLS`), falling back to the last verified
/// local payload and finally to `EMERGENCY_STARTER_SYNC_URLS`. Never runs in the background.
pub(crate) async fn fetch_verified_starter_sync_urls(app: &tauri::AppHandle) -> Vec<String> {
    let config_dir = app.path().app_config_dir().ok();
    let mut state = config_dir
        .as_deref()
        .and_then(|dir| load_update_state_in_dir(dir).ok())
        .unwrap_or_default();

    if let Ok(client) = build_update_http_client() {
        let mut endpoints = Vec::with_capacity(1 + FALLBACK_MANIFEST_URLS.len());
        endpoints.push(DEFAULT_MANIFEST_URL);
        endpoints.extend_from_slice(FALLBACK_MANIFEST_URLS);
        if let Ok(payload) = fetch_verified_manifest_from_endpoints(
            &client,
            &endpoints,
            state.last_seen_manifest_seq,
        )
        .await
        {
            let urls = validate_https_sync_list_urls(&payload.starter_sync_urls);
            state.last_seen_manifest_seq = payload.manifest_seq;
            state.last_verified_payload = Some(payload);
            if let Some(dir) = config_dir.as_deref() {
                let _ = save_update_state_in_dir(dir, &state);
            }
            if !urls.is_empty() {
                return urls;
            }
        }
    }

    if let Some(cached) = state.last_verified_payload.as_ref() {
        let cached_urls = validate_https_sync_list_urls(&cached.starter_sync_urls);
        if !cached_urls.is_empty() {
            return cached_urls;
        }
    }

    EMERGENCY_STARTER_SYNC_URLS
        .iter()
        .filter_map(|u| humoco_market::canonicalize_write_url(u).ok())
        .collect()
}

pub fn validate_https_download_url(raw_url: &str) -> Result<reqwest::Url, FrontendError> {
    let parsed = reqwest::Url::parse(raw_url.trim()).map_err(|e| {
        FrontendError::with_code(
            "error.update.invalidUrl",
            format!("Invalid update download URL: {e}"),
        )
    })?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err(FrontendError::with_code(
            "error.update.invalidUrl",
            format!("Update download URL must use HTTPS (got '{}').", raw_url),
        ));
    }
    Ok(parsed)
}

fn sanitize_artifact_filename(filename: &str) -> Result<&str, FrontendError> {
    let valid = !filename.is_empty()
        && filename.len() <= 128
        && !filename.contains('/')
        && !filename.contains('\\')
        && !filename.contains("..")
        && filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if !valid {
        return Err(FrontendError::with_code(
            "error.update.invalidManifest",
            format!(
                "Unsafe artifact filename '{}' in release manifest.",
                filename
            ),
        ));
    }
    Ok(filename)
}

pub fn https_only_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("Too many redirects while fetching update.");
        }
        if attempt.url().scheme() != "https" {
            let redirect_url = attempt.url().to_string();
            return attempt.error(format!("Refusing non-HTTPS redirect to '{redirect_url}'."));
        }
        attempt.follow()
    })
}

pub fn build_update_http_client() -> Result<reqwest::Client, FrontendError> {
    apply_platform_tls(reqwest::Client::builder())
        .user_agent(UPDATE_HTTP_USER_AGENT)
        .redirect(https_only_redirect_policy())
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| {
            FrontendError::with_code(
                "error.update.networkFailed",
                format!("Failed to construct update HTTP client: {e}"),
            )
        })
}

pub fn ensure_no_sensitive_operation_active(state: &AppState) -> Result<(), FrontendError> {
    if state.recovery_op_lock.try_lock().is_err()
        || state.backup_op_lock.try_lock().is_err()
        || state.post_op_lock.try_lock().is_err()
        || state.market_op_lock.try_lock().is_err()
    {
        return Err(FrontendError::with_code(
            "error.update.operationInProgress",
            "Cannot start update download while another sensitive wallet operation is in progress.",
        ));
    }
    let service_guard = state.service.try_lock().map_err(|_| {
        FrontendError::with_code(
            "error.update.operationInProgress",
            "Cannot start update download while wallet service is busy.",
        )
    })?;
    drop(service_guard);
    Ok(())
}

fn should_skip_auto_check(update_state: &UpdateState, force_manual: bool, now_secs: u64) -> bool {
    if force_manual {
        return false;
    }
    if !update_state.auto_check_opt_in {
        return true;
    }
    matches!(
        update_state.last_checked_at,
        Some(prev) if now_secs.saturating_sub(prev) < AUTO_CHECK_INTERVAL_SECS
    )
}

fn build_status_dto(
    checked: bool,
    current_version: &str,
    channel: &str,
    update_state: &UpdateState,
) -> FrontendUpdateStatusDto {
    let can_download = can_download_installer(channel);
    if let Some(payload) = &update_state.last_verified_payload {
        let update_available = is_newer_version(&payload.app.version, current_version);
        let artifact = current_artifact_key(channel).and_then(|key| payload.app.artifacts.get(key));
        FrontendUpdateStatusDto {
            checked,
            current_version: current_version.to_string(),
            update_available,
            latest_version: Some(payload.app.version.clone()),
            security: payload.app.security,
            requires_backup_notice: payload.app.requires_backup_notice,
            notes_i18n: payload.app.notes_i18n.clone(),
            dist_channel: channel.to_string(),
            can_download_installer: can_download,
            has_matching_artifact: artifact.is_some(),
            artifact_filename: artifact.map(|a| a.filename.clone()),
            artifact_bytes: artifact.map(|a| a.bytes),
            release_url: Some(payload.app.release_url.clone()),
            sync_latest_version: Some(payload.sync.latest_version.clone()),
            sync_release_url: Some(payload.sync.release_url.clone()),
            last_checked_at: update_state.last_checked_at,
            auto_check_opt_in: update_state.auto_check_opt_in,
        }
    } else {
        FrontendUpdateStatusDto {
            checked,
            current_version: current_version.to_string(),
            update_available: false,
            latest_version: None,
            security: false,
            requires_backup_notice: false,
            notes_i18n: BTreeMap::new(),
            dist_channel: channel.to_string(),
            can_download_installer: can_download,
            has_matching_artifact: false,
            artifact_filename: None,
            artifact_bytes: None,
            release_url: None,
            sync_latest_version: None,
            sync_release_url: None,
            last_checked_at: update_state.last_checked_at,
            auto_check_opt_in: update_state.auto_check_opt_in,
        }
    }
}

pub fn get_update_settings_impl(
    app: &tauri::AppHandle,
) -> Result<FrontendUpdateSettingsDto, FrontendError> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| FrontendError::from(e.to_string()))?;
    let state = load_update_state_in_dir(&config_dir)?;
    Ok(FrontendUpdateSettingsDto {
        auto_check_opt_in: state.auto_check_opt_in,
        last_checked_at: state.last_checked_at,
        dist_channel: DIST_CHANNEL.to_string(),
        can_download_installer: can_download_installer(DIST_CHANNEL),
        sync_latest_version: state
            .last_verified_payload
            .as_ref()
            .map(|p| p.sync.latest_version.clone()),
        sync_release_url: state
            .last_verified_payload
            .as_ref()
            .map(|p| p.sync.release_url.clone()),
    })
}

pub fn set_update_auto_check_impl(
    app: &tauri::AppHandle,
    enabled: bool,
) -> Result<FrontendUpdateSettingsDto, FrontendError> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| FrontendError::from(e.to_string()))?;
    let mut state = load_update_state_in_dir(&config_dir)?;
    state.auto_check_opt_in = enabled;
    save_update_state_in_dir(&config_dir, &state)?;
    get_update_settings_impl(app)
}

async fn fetch_verified_manifest_from_endpoints(
    client: &reqwest::Client,
    endpoints: &[&str],
    last_seen_seq: u64,
) -> Result<ReleaseManifestPayload, FrontendError> {
    let mut last_err = FrontendError::with_code(
        "error.update.networkFailed",
        "No update manifest endpoints configured.",
    );
    for endpoint in endpoints {
        let parsed = match validate_https_download_url(endpoint) {
            Ok(u) => u,
            Err(e) => {
                last_err = e;
                continue;
            }
        };
        match client.get(parsed).send().await {
            Ok(mut resp) if resp.status().is_success() => {
                let mut buf = Vec::new();
                let mut read_err: Option<FrontendError> = None;
                loop {
                    match resp.chunk().await {
                        Ok(Some(chunk)) => {
                            if buf.len().saturating_add(chunk.len()) > MAX_MANIFEST_BYTES {
                                read_err = Some(FrontendError::with_code(
                                    "error.update.invalidManifest",
                                    "Remote release manifest exceeded 64 KiB limit.",
                                ));
                                break;
                            }
                            buf.extend_from_slice(&chunk);
                        }
                        Ok(None) => break,
                        Err(e) => {
                            read_err = Some(FrontendError::with_code(
                                "error.update.networkFailed",
                                format!("Failed reading release manifest response: {e}"),
                            ));
                            break;
                        }
                    }
                }
                if let Some(err) = read_err {
                    last_err = err;
                    continue;
                }
                match parse_and_verify_manifest_envelope(
                    &buf,
                    ACTIVE_RELEASE_PUBKEY_HEX,
                    BACKUP_RELEASE_PUBKEY_HEX,
                )
                .and_then(|payload| {
                    verify_manifest_sequence(&payload, last_seen_seq)?;
                    Ok(payload)
                }) {
                    Ok(payload) => return Ok(payload),
                    Err(e) => {
                        last_err = e;
                        continue;
                    }
                }
            }
            Ok(resp) => {
                last_err = FrontendError::with_code(
                    "error.update.networkFailed",
                    format!("Update manifest request returned HTTP {}", resp.status()),
                );
            }
            Err(e) => {
                last_err = FrontendError::with_code(
                    "error.update.networkFailed",
                    format!("Update manifest fetch failed: {e}"),
                );
            }
        }
    }
    Err(last_err)
}

pub async fn check_for_updates_impl(
    app: &tauri::AppHandle,
    force_manual: bool,
) -> Result<FrontendUpdateStatusDto, FrontendError> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| FrontendError::from(e.to_string()))?;
    let mut update_state = load_update_state_in_dir(&config_dir)?;
    let current_version = app.package_info().version.to_string();
    let now_secs = now_unix_secs();

    if should_skip_auto_check(&update_state, force_manual, now_secs) {
        return Ok(build_status_dto(
            false,
            &current_version,
            DIST_CHANNEL,
            &update_state,
        ));
    }

    let client = build_update_http_client()?;
    let mut endpoints = Vec::with_capacity(1 + FALLBACK_MANIFEST_URLS.len());
    endpoints.push(DEFAULT_MANIFEST_URL);
    endpoints.extend_from_slice(FALLBACK_MANIFEST_URLS);

    let payload = fetch_verified_manifest_from_endpoints(
        &client,
        &endpoints,
        update_state.last_seen_manifest_seq,
    )
    .await?;

    update_state.last_seen_manifest_seq = payload.manifest_seq;
    update_state.last_checked_at = Some(now_secs);
    update_state.last_verified_payload = Some(payload);
    save_update_state_in_dir(&config_dir, &update_state)?;

    Ok(build_status_dto(
        true,
        &current_version,
        DIST_CHANNEL,
        &update_state,
    ))
}

fn stream_chunk_verified(
    chunk: &[u8],
    file: &mut File,
    hasher: &mut Sha256,
    total_written: &mut u64,
    max_bytes: u64,
) -> Result<(), FrontendError> {
    let next_total = total_written
        .checked_add(chunk.len() as u64)
        .ok_or_else(|| {
            FrontendError::with_code(
                "error.update.downloadTooLarge",
                "Update download size overflow.",
            )
        })?;
    if next_total > max_bytes {
        return Err(FrontendError::with_code(
            "error.update.downloadTooLarge",
            format!(
                "Update download exceeded maximum size limit ({} bytes).",
                max_bytes
            ),
        ));
    }
    file.write_all(chunk).map_err(|e| {
        FrontendError::with_code(
            "error.update.downloadWriteFailed",
            format!("Failed writing temporary update installer: {e}"),
        )
    })?;
    hasher.update(chunk);
    *total_written = next_total;
    Ok(())
}

pub fn finalize_verified_download_file(
    temp_path: &Path,
    dest_path: &Path,
    total_written: u64,
    actual_sha256_hex: &str,
    expected_bytes: u64,
    expected_sha256_hex: &str,
) -> Result<(), FrontendError> {
    let mut guard = TempFileCleanupGuard::new(temp_path.to_path_buf());
    if total_written != expected_bytes {
        return Err(FrontendError::with_code(
            "error.update.hashMismatch",
            format!(
                "Downloaded file size mismatch (expected {} bytes, got {}).",
                expected_bytes, total_written
            ),
        ));
    }
    if !actual_sha256_hex.eq_ignore_ascii_case(expected_sha256_hex.trim()) {
        return Err(FrontendError::with_code(
            "error.update.hashMismatch",
            "Downloaded installer SHA-256 verification failed.",
        ));
    }
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            FrontendError::with_code(
                "error.update.downloadWriteFailed",
                format!("Failed creating destination directory: {e}"),
            )
        })?;
    }
    fs::rename(temp_path, dest_path).map_err(|e| {
        FrontendError::with_code(
            "error.update.downloadWriteFailed",
            format!("Failed moving verified installer into destination directory: {e}"),
        )
    })?;
    guard.disarm();
    Ok(())
}

#[cfg(test)]
pub(crate) fn write_and_verify_chunks_for_test(
    chunks: &[&[u8]],
    temp_dir: &Path,
    dest_path: &Path,
    expected_bytes: u64,
    expected_sha256_hex: &str,
    max_bytes: u64,
) -> Result<(), FrontendError> {
    fs::create_dir_all(temp_dir).unwrap();
    let temp_path = temp_dir.join(format!(".tmp-download-{}", uuid::Uuid::new_v4()));
    let mut guard = TempFileCleanupGuard::new(temp_path.clone());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)
        .map_err(|e| FrontendError::with_code("error.update.downloadWriteFailed", e.to_string()))?;
    let mut hasher = Sha256::new();
    let mut total_written = 0u64;
    for chunk in chunks {
        stream_chunk_verified(chunk, &mut file, &mut hasher, &mut total_written, max_bytes)?;
    }
    file.sync_all()
        .map_err(|e| FrontendError::with_code("error.update.downloadWriteFailed", e.to_string()))?;
    drop(file);
    guard.disarm();
    let actual_hex = hex::encode(hasher.finalize());
    finalize_verified_download_file(
        &temp_path,
        dest_path,
        total_written,
        &actual_hex,
        expected_bytes,
        expected_sha256_hex,
    )
}

pub async fn download_verified_update_for_channel<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    channel: &str,
) -> Result<FrontendUpdateDownloadResultDto, FrontendError> {
    if !can_download_installer(channel) {
        return Err(FrontendError::with_code(
            "error.update.channelNotDownloadable",
            format!(
                "Direct installer downloads are disabled for distribution channel '{channel}'."
            ),
        ));
    }
    ensure_no_sensitive_operation_active(state)?;

    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| FrontendError::from(e.to_string()))?;
    let update_state = load_update_state_in_dir(&config_dir)?;
    let payload = update_state.last_verified_payload.ok_or_else(|| {
        FrontendError::with_code(
            "error.update.noVerifiedManifest",
            "No verified release manifest available; check for updates first.",
        )
    })?;

    let artifact_key = current_artifact_key(channel).ok_or_else(|| {
        FrontendError::with_code(
            "error.update.noMatchingArtifact",
            format!(
                "No signed artifact key defined for channel '{channel}' and arch '{}'.",
                std::env::consts::ARCH
            ),
        )
    })?;
    let artifact = payload.app.artifacts.get(artifact_key).ok_or_else(|| {
        FrontendError::with_code(
            "error.update.noMatchingArtifact",
            format!("Release manifest does not include artifact '{artifact_key}'."),
        )
    })?;

    if artifact.bytes == 0 || artifact.bytes > MAX_INSTALLER_BYTES {
        return Err(FrontendError::with_code(
            "error.update.downloadTooLarge",
            "Signed artifact size exceeds allowed bounds.",
        ));
    }

    let safe_filename = sanitize_artifact_filename(&artifact.filename)?;
    let url = validate_https_download_url(&artifact.url)?;

    let download_dir = app
        .path()
        .download_dir()
        .or_else(|_| app.path().app_cache_dir())
        .map_err(|e| FrontendError::from(e.to_string()))?;
    fs::create_dir_all(&download_dir).map_err(|e| {
        FrontendError::with_code(
            "error.update.downloadWriteFailed",
            format!("Failed creating download directory: {e}"),
        )
    })?;

    let temp_path = download_dir.join(format!(".humoco-update-{}.tmp", uuid::Uuid::new_v4()));
    let dest_path = download_dir.join(safe_filename);
    let mut temp_guard = TempFileCleanupGuard::new(temp_path.clone());

    let client = apply_platform_tls(reqwest::Client::builder())
        .user_agent(UPDATE_HTTP_USER_AGENT)
        .redirect(https_only_redirect_policy())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| {
            FrontendError::with_code(
                "error.update.networkFailed",
                format!("Failed building update download HTTP client: {e}"),
            )
        })?;

    let mut resp = client.get(url).send().await.map_err(|e| {
        FrontendError::with_code(
            "error.update.networkFailed",
            format!("Update download failed: {e}"),
        )
    })?;
    if !resp.status().is_success() {
        return Err(FrontendError::with_code(
            "error.update.networkFailed",
            format!("Update download returned HTTP {}", resp.status()),
        ));
    }

    let mut temp_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)
        .map_err(|e| {
            FrontendError::with_code(
                "error.update.downloadWriteFailed",
                format!("Failed creating temporary installer file: {e}"),
            )
        })?;
    let mut hasher = Sha256::new();
    let mut total_written = 0u64;

    while let Some(chunk) = resp.chunk().await.map_err(|e| {
        FrontendError::with_code(
            "error.update.networkFailed",
            format!("Update download stream interrupted: {e}"),
        )
    })? {
        stream_chunk_verified(
            &chunk,
            &mut temp_file,
            &mut hasher,
            &mut total_written,
            MAX_INSTALLER_BYTES,
        )?;
    }

    temp_file.sync_all().map_err(|e| {
        FrontendError::with_code(
            "error.update.downloadWriteFailed",
            format!("Failed syncing temporary installer file: {e}"),
        )
    })?;
    drop(temp_file);
    temp_guard.disarm();

    let actual_sha256_hex = hex::encode(hasher.finalize());
    finalize_verified_download_file(
        &temp_path,
        &dest_path,
        total_written,
        &actual_sha256_hex,
        artifact.bytes,
        &artifact.sha256,
    )?;

    let saved_path_str = dest_path.to_string_lossy().to_string();
    let is_android_apk = channel == "apk";
    let mut opened_installer = false;
    if !is_android_apk {
        if let Err(active_err) = ensure_no_sensitive_operation_active(state) {
            log::warn!(
                "Verified installer saved to '{}' but skipping OS auto-open because a sensitive wallet operation became active: {}",
                saved_path_str,
                active_err.message
            );
        } else if let Err(err) = app.opener().open_path(&saved_path_str, None::<&str>) {
            log::warn!(
                "Downloaded installer saved to '{}' but OS opener returned: {}",
                saved_path_str,
                err
            );
        } else {
            opened_installer = true;
        }
    }

    Ok(FrontendUpdateDownloadResultDto {
        saved_path: saved_path_str,
        sha256: actual_sha256_hex,
        bytes: total_written,
        opened_installer,
        saved_to_downloads_only: is_android_apk,
        dist_channel: channel.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(prefix: &str) -> TempDirGuard {
        let dir = std::env::temp_dir().join(format!("{prefix}_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        TempDirGuard(dir)
    }

    fn sample_payload(seq: u64) -> ReleaseManifestPayload {
        let mut notes = BTreeMap::new();
        notes.insert("en".to_string(), "Security and sync update.".to_string());
        notes.insert(
            "de".to_string(),
            "Sicherheits- und Sync-Update.".to_string(),
        );
        let mut artifacts = BTreeMap::new();
        artifacts.insert(
            "linux-x86_64-appimage".to_string(),
            ReleaseArtifactSpec {
                url: "https://example.org/Human-Money-App_1.0.0_amd64.AppImage".to_string(),
                sha256: "ab".repeat(32),
                bytes: 1024,
                filename: "Human-Money-App_1.0.0_amd64.AppImage".to_string(),
            },
        );
        artifacts.insert(
            "android-universal-apk".to_string(),
            ReleaseArtifactSpec {
                url: "https://example.org/Human-Money-App_1.0.0.apk".to_string(),
                sha256: "cd".repeat(32),
                bytes: 2048,
                filename: "Human-Money-App_1.0.0.apk".to_string(),
            },
        );
        ReleaseManifestPayload {
            schema_version: 1,
            manifest_seq: seq,
            published_at: "2026-12-01T12:00:00Z".to_string(),
            app: ReleaseAppSection {
                version: "1.0.0".to_string(),
                security: true,
                min_safe_version: None,
                requires_backup_notice: true,
                notes_i18n: notes,
                release_url: "https://github.com/minutogit/human-money-app/releases/tag/v1.0.0"
                    .to_string(),
                artifacts,
            },
            sync: ReleaseSyncSection {
                latest_version: "0.1.6".to_string(),
                min_protocol_version: 1,
                security: false,
                php_zip_url: "https://example.org/humoco-sync-php-0.1.6.zip".to_string(),
                php_zip_sha256: "ef".repeat(32),
                release_url: "https://github.com/minutogit/humoco-sync/releases/tag/v0.1.6"
                    .to_string(),
            },
            starter_sync_urls: Vec::new(),
        }
    }

    fn sign_envelope_bytes(
        payload: &ReleaseManifestPayload,
        key_id: &str,
        seed_byte: u8,
    ) -> Vec<u8> {
        let signing_key = SigningKey::from_bytes(&[seed_byte; 32]);
        let payload_bytes = serde_json::to_vec(payload).unwrap();
        let mut msg = Vec::from(MANIFEST_DOMAIN_PREFIX);
        msg.extend_from_slice(&payload_bytes);
        let sig = signing_key.sign(&msg);
        let env = ReleaseManifestEnvelope {
            payload_b64: base64::engine::general_purpose::STANDARD.encode(&payload_bytes),
            key_id: key_id.to_string(),
            sig: hex::encode(sig.to_bytes()),
        };
        serde_json::to_vec(&env).unwrap()
    }

    #[test]
    fn verify_manifest_accepts_active_and_backup_keys() {
        let payload = sample_payload(42);
        let active_env = sign_envelope_bytes(&payload, ACTIVE_RELEASE_KEY_ID, 0x51);
        let parsed_active = parse_and_verify_manifest_envelope(
            &active_env,
            ACTIVE_RELEASE_PUBKEY_HEX,
            BACKUP_RELEASE_PUBKEY_HEX,
        )
        .unwrap();
        assert_eq!(parsed_active, payload);

        let backup_env = sign_envelope_bytes(&payload, BACKUP_RELEASE_KEY_ID, 0x52);
        let parsed_backup = parse_and_verify_manifest_envelope(
            &backup_env,
            ACTIVE_RELEASE_PUBKEY_HEX,
            BACKUP_RELEASE_PUBKEY_HEX,
        )
        .unwrap();
        assert_eq!(parsed_backup, payload);
    }

    #[test]
    fn verify_manifest_rejects_tamper_unknown_key_and_wrong_sig() {
        let payload = sample_payload(10);
        let raw = sign_envelope_bytes(&payload, ACTIVE_RELEASE_KEY_ID, 0x51);
        let mut env: ReleaseManifestEnvelope = serde_json::from_slice(&raw).unwrap();

        // Unknown key_id
        let mut bad_key = env.clone();
        bad_key.key_id = "release-v99".to_string();
        let err = parse_and_verify_manifest_envelope(
            &serde_json::to_vec(&bad_key).unwrap(),
            ACTIVE_RELEASE_PUBKEY_HEX,
            BACKUP_RELEASE_PUBKEY_HEX,
        )
        .unwrap_err();
        assert_eq!(err.code, "error.update.invalidSignature");

        // Wrong signature (signed by backup key under active key_id)
        let wrong_sig_raw = sign_envelope_bytes(&payload, ACTIVE_RELEASE_KEY_ID, 0x52);
        let err_sig = parse_and_verify_manifest_envelope(
            &wrong_sig_raw,
            ACTIVE_RELEASE_PUBKEY_HEX,
            BACKUP_RELEASE_PUBKEY_HEX,
        )
        .unwrap_err();
        assert_eq!(err_sig.code, "error.update.invalidSignature");

        // Tampered payload
        let mut tampered_payload = payload.clone();
        tampered_payload.app.version = "9.9.9".to_string();
        env.payload_b64 = base64::engine::general_purpose::STANDARD
            .encode(serde_json::to_vec(&tampered_payload).unwrap());
        let err_tamper = parse_and_verify_manifest_envelope(
            &serde_json::to_vec(&env).unwrap(),
            ACTIVE_RELEASE_PUBKEY_HEX,
            BACKUP_RELEASE_PUBKEY_HEX,
        )
        .unwrap_err();
        assert_eq!(err_tamper.code, "error.update.invalidSignature");
    }

    #[test]
    fn verify_manifest_rejects_replay_rollback() {
        let old_payload = sample_payload(41);
        let err = verify_manifest_sequence(&old_payload, 42).unwrap_err();
        assert_eq!(err.code, "error.update.replayDetected");

        let equal_payload = sample_payload(42);
        assert!(verify_manifest_sequence(&equal_payload, 42).is_ok());
    }

    #[test]
    fn verified_stream_download_deletes_temp_on_sha_or_size_mismatch_and_commits_on_match() {
        let dir = temp_dir("humoco_update_dl");
        let content = b"hello-verified-installer-payload";
        let expected_sha = hex::encode(Sha256::digest(content));

        // 1) Wrong SHA-256 -> error + temp file deleted + no dest
        let dest_bad_sha = dir.0.join("bad_sha.bin");
        let err_sha = write_and_verify_chunks_for_test(
            &[content],
            &dir.0,
            &dest_bad_sha,
            content.len() as u64,
            &"00".repeat(32),
            MAX_INSTALLER_BYTES,
        )
        .unwrap_err();
        assert_eq!(err_sha.code, "error.update.hashMismatch");
        assert!(!dest_bad_sha.exists());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

        // 2) Wrong size -> error + temp file deleted + no dest
        let dest_bad_len = dir.0.join("bad_len.bin");
        let err_len = write_and_verify_chunks_for_test(
            &[content],
            &dir.0,
            &dest_bad_len,
            (content.len() + 1) as u64,
            &expected_sha,
            MAX_INSTALLER_BYTES,
        )
        .unwrap_err();
        assert_eq!(err_len.code, "error.update.hashMismatch");
        assert!(!dest_bad_len.exists());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

        // 3) Stream exceeds hard max cap -> error + temp file deleted
        let dest_too_big = dir.0.join("too_big.bin");
        let err_cap = write_and_verify_chunks_for_test(
            &[b"hello-", b"world"],
            &dir.0,
            &dest_too_big,
            11,
            &expected_sha,
            10,
        )
        .unwrap_err();
        assert_eq!(err_cap.code, "error.update.downloadTooLarge");
        assert!(!dest_too_big.exists());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

        // 4) Exact multi-chunk match -> committed atomically, no leftover temp files
        let dest_ok = dir.0.join("ok.bin");
        write_and_verify_chunks_for_test(
            &[&content[..10], &content[10..]],
            &dir.0,
            &dest_ok,
            content.len() as u64,
            &expected_sha,
            MAX_INSTALLER_BYTES,
        )
        .unwrap();
        assert_eq!(fs::read(&dest_ok).unwrap(), content);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn https_url_channel_guards_and_arch_matching_work() {
        assert_eq!(
            validate_https_download_url("http://example.org/app.apk")
                .unwrap_err()
                .code,
            "error.update.invalidUrl"
        );
        assert!(validate_https_download_url("https://example.org/app.apk").is_ok());

        for ch in ["nsis", "dmg", "appimage", "apk"] {
            assert!(can_download_installer(ch), "{ch} should allow download");
        }
        for ch in ["fdroid", "deb", "play", "ios", "dev", "unknown"] {
            assert!(!can_download_installer(ch), "{ch} must deny download");
        }

        assert_eq!(
            artifact_key_for_platform("nsis", "x86_64"),
            Some("windows-x86_64-nsis")
        );
        assert_eq!(
            artifact_key_for_platform("dmg", "aarch64"),
            Some("darwin-universal-dmg")
        );
        assert_eq!(
            artifact_key_for_platform("appimage", "x86_64"),
            Some("linux-x86_64-appimage")
        );
        assert_eq!(
            artifact_key_for_platform("apk", "aarch64"),
            Some("android-universal-apk")
        );
        assert_eq!(artifact_key_for_platform("fdroid", "aarch64"), None);
    }

    #[test]
    fn update_state_persists_atomically_and_semver_compares_accurately() {
        let dir = temp_dir("humoco_update_state");
        let initial = load_update_state_in_dir(&dir.0).unwrap();
        assert!(!initial.auto_check_opt_in);
        assert_eq!(initial.last_seen_manifest_seq, 0);

        let saved = UpdateState {
            last_seen_manifest_seq: 7,
            last_checked_at: Some(1_700_000_000),
            auto_check_opt_in: true,
            last_verified_payload: Some(sample_payload(7)),
        };
        save_update_state_in_dir(&dir.0, &saved).unwrap();
        let reloaded = load_update_state_in_dir(&dir.0).unwrap();
        assert!(reloaded.auto_check_opt_in);
        assert_eq!(reloaded.last_seen_manifest_seq, 7);
        assert_eq!(reloaded.last_checked_at, Some(1_700_000_000));
        assert_eq!(
            reloaded.last_verified_payload.as_ref().unwrap().app.version,
            "1.0.0"
        );

        assert!(is_newer_version("1.0.0", "0.5.16"));
        assert!(is_newer_version("1.0.0", "1.0.0-rc1"));
        assert!(!is_newer_version("0.5.16", "0.5.16"));
        assert!(!is_newer_version("0.5.15", "0.5.16"));
        assert!(!is_newer_version("1.0.0-rc1", "1.0.0"));
    }

    #[tokio::test]
    async fn download_guard_rejects_store_channel_and_busy_op_lock() {
        let dir = temp_dir("humoco_update_guard");
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let service = crate::test_support::setup_test_app(
            &dir.0,
            "Update Test",
            crate::test_support::ALICE_PHRASE,
            "pw-1234",
        );
        let state = crate::test_support::create_test_state(service);

        for store_ch in ["fdroid", "deb", "play", "ios", "dev"] {
            let err = download_verified_update_for_channel(app.handle(), &state, store_ch)
                .await
                .unwrap_err();
            assert_eq!(err.code, "error.update.channelNotDownloadable");
        }

        let busy_guard = state.backup_op_lock.lock().await;
        let busy_err = download_verified_update_for_channel(app.handle(), &state, "appimage")
            .await
            .unwrap_err();
        assert_eq!(busy_err.code, "error.update.operationInProgress");
        drop(busy_guard);

        let no_manifest_err =
            download_verified_update_for_channel(app.handle(), &state, "appimage")
                .await
                .unwrap_err();
        assert_eq!(no_manifest_err.code, "error.update.noVerifiedManifest");
    }

    #[test]
    fn parse_and_verify_accepts_independent_node_cli_signed_envelope_and_rejects_tamper() {
        // Fixture produced independently by `scripts/release-manifest.mjs signReleaseManifest` using seed 0x51*32
        let cli_envelope = r#"{"payload_b64":"eyJzY2hlbWFfdmVyc2lvbiI6MSwibWFuaWZlc3Rfc2VxIjo5LCJwdWJsaXNoZWRfYXQiOiIyMDI2LTEyLTAxVDEyOjAwOjAwWiIsImFwcCI6eyJ2ZXJzaW9uIjoiMS4wLjAiLCJzZWN1cml0eSI6ZmFsc2UsIm1pbl9zYWZlX3ZlcnNpb24iOm51bGwsInJlcXVpcmVzX2JhY2t1cF9ub3RpY2UiOmZhbHNlLCJub3Rlc19pMThuIjp7ImVuIjoiQ3Jvc3MtbGFuZ3VhZ2UgQ0xJIHZlY3RvciJ9LCJyZWxlYXNlX3VybCI6Imh0dHBzOi8vZ2l0aHViLmNvbS9taW51dG9naXQvaHVtYW4tbW9uZXktYXBwL3JlbGVhc2VzL3RhZy92MS4wLjAiLCJhcnRpZmFjdHMiOnsibGludXgteDg2XzY0LWFwcGltYWdlIjp7InVybCI6Imh0dHBzOi8vZ2l0aHViLmNvbS9taW51dG9naXQvaHVtYW4tbW9uZXktYXBwL3JlbGVhc2VzL2Rvd25sb2FkL3YxLjAuMC9IdW1hbi1Nb25leS1BcHBfMS4wLjBfYW1kNjQuQXBwSW1hZ2UiLCJzaGEyNTYiOiJhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhIiwiYnl0ZXMiOjEyMzQ1NiwiZmlsZW5hbWUiOiJIdW1hbi1Nb25leS1BcHBfMS4wLjBfYW1kNjQuQXBwSW1hZ2UifX19LCJzeW5jIjp7ImxhdGVzdF92ZXJzaW9uIjoiMC4xLjYiLCJtaW5fcHJvdG9jb2xfdmVyc2lvbiI6MSwic2VjdXJpdHkiOmZhbHNlLCJwaHBfemlwX3VybCI6Imh0dHBzOi8vZ2l0aHViLmNvbS9taW51dG9naXQvaHVtb2NvLXN5bmMvcmVsZWFzZXMvZG93bmxvYWQvdjAuMS42L2h1bW9jby1zeW5jLXBocC0wLjEuNi56aXAiLCJwaHBfemlwX3NoYTI1NiI6ImJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmIiLCJyZWxlYXNlX3VybCI6Imh0dHBzOi8vZ2l0aHViLmNvbS9taW51dG9naXQvaHVtb2NvLXN5bmMvcmVsZWFzZXMvdGFnL3YwLjEuNiJ9fQ==","key_id":"release-v1","sig":"cad0d01e353f6aec687eee9eded584e9166f8a0454c01a955c20152a8197d82d2591807859f69eccb302032b8907f1c370130e021ce7867ceded6c87b8350502"}"#;
        let verified = parse_and_verify_manifest_envelope(
            cli_envelope.as_bytes(),
            ACTIVE_RELEASE_PUBKEY_HEX,
            BACKUP_RELEASE_PUBKEY_HEX,
        )
        .unwrap();
        assert_eq!(verified.manifest_seq, 9);
        assert_eq!(
            verified.app.notes_i18n.get("en").map(String::as_str),
            Some("Cross-language CLI vector")
        );
        assert_eq!(
            verified
                .app
                .artifacts
                .get("linux-x86_64-appimage")
                .expect("artifact present")
                .bytes,
            123_456
        );
        assert_eq!(verified.sync.latest_version, "0.1.6");

        // Corrupt 1 hex nibble of sig -> must fail signature verification
        let mut tampered_env: ReleaseManifestEnvelope = serde_json::from_str(cli_envelope).unwrap();
        let last_ch = if tampered_env.sig.ends_with('0') {
            '1'
        } else {
            '0'
        };
        tampered_env.sig.pop();
        tampered_env.sig.push(last_ch);
        let err = parse_and_verify_manifest_envelope(
            &serde_json::to_vec(&tampered_env).unwrap(),
            ACTIVE_RELEASE_PUBKEY_HEX,
            BACKUP_RELEASE_PUBKEY_HEX,
        )
        .unwrap_err();
        assert_eq!(err.code, "error.update.invalidSignature");
    }

    #[test]
    fn should_skip_auto_check_enforces_opt_in_and_weekly_boundary() {
        let now = 1_700_000_000u64;
        let opt_out = UpdateState {
            auto_check_opt_in: false,
            last_checked_at: None,
            ..Default::default()
        };
        assert!(should_skip_auto_check(&opt_out, false, now));
        assert!(!should_skip_auto_check(&opt_out, true, now));

        let just_under_7d = UpdateState {
            auto_check_opt_in: true,
            last_checked_at: Some(now - (AUTO_CHECK_INTERVAL_SECS - 1)),
            ..Default::default()
        };
        assert!(should_skip_auto_check(&just_under_7d, false, now));
        assert!(!should_skip_auto_check(&just_under_7d, true, now));

        let exact_7d = UpdateState {
            auto_check_opt_in: true,
            last_checked_at: Some(now - AUTO_CHECK_INTERVAL_SECS),
            ..Default::default()
        };
        assert!(!should_skip_auto_check(&exact_7d, false, now));
    }

    #[test]
    fn sanitize_artifact_filename_rejects_traversal_and_oversize_and_accepts_safe_names() {
        assert_eq!(
            sanitize_artifact_filename("Human-Money-App_1.0.0.apk").unwrap(),
            "Human-Money-App_1.0.0.apk"
        );
        let over_len = "a".repeat(129);
        for bad in [
            "",
            "../evil.apk",
            "dir/file.exe",
            r"dir\file.exe",
            &over_len,
        ] {
            let err = sanitize_artifact_filename(bad).unwrap_err();
            assert_eq!(
                err.code, "error.update.invalidManifest",
                "filename '{bad}' must be rejected"
            );
        }
    }

    #[test]
    fn verify_manifest_rejects_unsupported_schema_versions_and_oversized_envelope() {
        for bad_schema in [0u32, 2u32] {
            let mut p = sample_payload(12);
            p.schema_version = bad_schema;
            let raw = sign_envelope_bytes(&p, ACTIVE_RELEASE_KEY_ID, 0x51);
            let err = parse_and_verify_manifest_envelope(
                &raw,
                ACTIVE_RELEASE_PUBKEY_HEX,
                BACKUP_RELEASE_PUBKEY_HEX,
            )
            .unwrap_err();
            assert_eq!(err.code, "error.update.invalidManifest");
            assert!(err.message.contains("schema_version"));
        }

        let oversized = vec![b' '; MAX_MANIFEST_BYTES + 1];
        let err = parse_and_verify_manifest_envelope(
            &oversized,
            ACTIVE_RELEASE_PUBKEY_HEX,
            BACKUP_RELEASE_PUBKEY_HEX,
        )
        .unwrap_err();
        assert_eq!(err.code, "error.update.invalidManifest");
        assert!(err.message.contains("exceeds maximum size"));
    }

    #[test]
    fn validate_https_sync_list_urls_filters_unsafe_and_recursive_entries() {
        assert!(is_json_list_url(
            "https://verein.example/sync-list.JSON?v=1"
        ));
        assert!(!is_json_list_url("https://sync.example/sync.php"));

        let mut inputs = vec![
            "".to_string(),
            "https://sync1.example.org".to_string(),
            "https://sync1.example.org/sync.php".to_string(), // duplicate after canonicalize
            "http://insecure.example.org/sync.php".to_string(),
            "https://127.0.0.1/sync.php".to_string(),
            "https://192.168.1.10/sync.php".to_string(),
            "https://nested.example.org/other-list.json".to_string(),
            "https://bad\nline.example.org".to_string(),
            "https://bad.example.org/my path".to_string(),
            "https://club.example.org/community".to_string(),
        ];
        for i in 0..25 {
            inputs.push(format!("https://extra{i}.example.org"));
        }
        let filtered = validate_https_sync_list_urls(&inputs);
        assert_eq!(filtered.len(), MAX_STARTER_SYNC_LIST_URLS);
        assert_eq!(filtered[0], "https://sync1.example.org/sync.php");
        assert_eq!(filtered[1], "https://club.example.org/community/sync.php");
        assert!(filtered
            .iter()
            .all(|u| u.starts_with("https://") && !is_json_list_url(u)));
    }
}
