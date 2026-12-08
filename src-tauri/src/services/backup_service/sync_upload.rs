use super::*;
use crate::{
    models::{BackupDeltaContainer, FrontendAutoBackupStatusDto, FrontendBackupSyncResult},
    services::{
        common::{collect_backup_sync_targets, normalize_sync_url, DropChannelSigner},
        fs_helpers::collect_custom_standards,
    },
    AppState,
};
use chrono::Utc;

pub(crate) fn is_older_than_14_days(last_backup_at: &Option<String>) -> bool {
    let Some(ts_str) = last_backup_at else {
        return true;
    };
    let Ok(ts) = chrono::DateTime::parse_from_rfc3339(ts_str) else {
        return true;
    };
    let now = Utc::now();
    now.signed_duration_since(ts.with_timezone(&Utc)).num_days() >= 14
}

pub fn compute_backup_status_dto(
    security_policy: &crate::settings::SecurityPolicy,
    lifecycle: &crate::settings::InternalLifecycleState,
    has_own_sync: bool,
) -> FrontendAutoBackupStatusDto {
    let sync_backup_enabled = security_policy.sync_backup_enabled;
    let last_sync_backup_at = lifecycle.last_sync_backup_at.clone();

    let has_friend_syncs = security_policy.market_selected_syncs.iter().any(|d| {
        !d.write_url.trim().is_empty()
            && !crate::services::sync_endpoints::is_endpoint_revoked(&d.status)
    });
    let has_public_syncs = security_policy.public_syncs.iter().any(|d| {
        d.enabled
            && !d.write_url.trim().is_empty()
            && !crate::services::sync_endpoints::is_endpoint_revoked(&d.status)
    });
    let has_authorized_sync_backup_target =
        has_friend_syncs || has_public_syncs || has_own_sync || last_sync_backup_at.is_some();

    let folder_str_opt = security_policy
        .backup_sync_folder
        .as_ref()
        .filter(|f| !f.trim().is_empty());
    let local_configured = folder_str_opt.is_some();
    let folder_str = folder_str_opt.cloned();

    let local_connected = if let Some(ref path_str) = folder_str {
        Path::new(path_str).is_dir()
    } else {
        false
    };

    let local_current = local_configured
        && local_connected
        && !lifecycle.backup_dirty
        && !is_older_than_14_days(&lifecycle.last_backup_at);
    let sync_current = sync_backup_enabled
        && has_authorized_sync_backup_target
        && !lifecycle.backup_dirty
        && last_sync_backup_at.is_some()
        && !is_older_than_14_days(&last_sync_backup_at);

    let has_sync_target = sync_backup_enabled && has_authorized_sync_backup_target;

    let status = if !local_configured && !has_sync_target {
        "notConfigured"
    } else if local_current || sync_current {
        "ok"
    } else if local_configured && !local_connected && !sync_current {
        "disconnected"
    } else if lifecycle.backup_dirty {
        "pending"
    } else {
        "warning"
    };

    FrontendAutoBackupStatusDto {
        status: status.to_string(),
        last_backup_at: lifecycle.last_backup_at.clone(),
        backup_dirty: lifecycle.backup_dirty,
        sync_folder: folder_str,
        changed_blobs: None,
        sync_backup_enabled,
        last_sync_backup_at,
        has_authorized_sync_backup_target,
    }
}

pub(crate) fn get_backup_status_impl(
    state: &AppState,
) -> Result<FrontendAutoBackupStatusDto, FrontendError> {
    let mut service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let security_policy = state
        .get_or_load_security_policy(&mut service, None)
        .map_err(FrontendError::from)?;
    let lifecycle = state
        .get_or_load_internal_lifecycle(&mut service, None)
        .map_err(FrontendError::from)?;
    let has_own_sync = state
        .get_or_load_own_sync_descriptor(&mut service, None)?
        .is_some_and(|d| !d.write_url.trim().is_empty());
    Ok(compute_backup_status_dto(
        &security_policy,
        &lifecycle,
        has_own_sync,
    ))
}

pub(crate) fn run_auto_backup_sync_impl(
    state: &AppState,
    app: &tauri::AppHandle,
) -> Result<FrontendAutoBackupStatusDto, FrontendError> {
    run_auto_backup_sync_with_standards_impl(state, || collect_custom_standards(app))
}

pub(crate) fn run_auto_backup_sync_with_standards_impl(
    state: &AppState,
    load_custom_standards: impl FnOnce() -> HashMap<String, String>,
) -> Result<FrontendAutoBackupStatusDto, FrontendError> {
    let (session, resolved_pw) =
        state.authorize_and_begin_session_secret(crate::state::RequiredAccess::DailyPay, None)?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let (security_policy, mut lifecycle, has_own_sync) = state.with_session_required(
        &session,
        "Active wallet session changed before auto-backup sync",
        |service| {
            let sp = state
                .get_or_load_security_policy(service, pw)
                .map_err(FrontendError::from)?;
            let lc = state
                .get_or_load_internal_lifecycle(service, pw)
                .map_err(FrontendError::from)?;
            let has_own = state
                .get_or_load_own_sync_descriptor(service, pw)?
                .is_some_and(|d| !d.write_url.trim().is_empty());
            Ok((sp, lc, has_own))
        },
    )?;

    let folder_str = match &security_policy.backup_sync_folder {
        Some(f) if !f.trim().is_empty() => f.clone(),
        _ => {
            return Ok(compute_backup_status_dto(
                &security_policy,
                &lifecycle,
                has_own_sync,
            ));
        }
    };

    if !security_policy.auto_backup_enabled
        || security_policy.backup_protection_mode.as_deref() == Some("custom_password")
    {
        return Ok(compute_backup_status_dto(
            &security_policy,
            &lifecycle,
            has_own_sync,
        ));
    }

    let folder_path = Path::new(&folder_str);
    // Crucial USB safety check: verify is_dir(), NEVER call fs::create_dir_all if the folder is missing.
    if !folder_path.is_dir() {
        if !lifecycle.backup_dirty {
            if let Ok(Some(updated)) =
                state.mutate_internal_lifecycle_for_session(&session, pw, |lc| {
                    lc.backup_dirty = true;
                    true
                })
            {
                lifecycle = updated;
            }
        }
        return Ok(compute_backup_status_dto(
            &security_policy,
            &lifecycle,
            has_own_sync,
        ));
    }

    let custom_standards = load_custom_standards();

    let sync_res = state.with_session(&session, |service| {
        if let Err(e) = service.require_access_mode(human_money_core::AccessMode::DailyPay, pw) {
            return Ok(Err(FrontendError::from(e)));
        }
        let target_dir = resolve_profile_backup_subdir(folder_path, service)?;
        let outcome = sync_backup_folder_impl(
            &target_dir,
            "mnemonic",
            BackupProtection::MnemonicOnly,
            None,
            false,
            service,
            custom_standards,
        );
        match outcome {
            Ok(summary) => {
                let updated_lc = state
                    .mutate_internal_lifecycle(service, pw, |lc| {
                        lc.last_backup_at = Some(summary.timestamp.clone());
                        lc.backup_dirty = false;
                    })
                    .ok();
                Ok(Ok((summary, updated_lc)))
            }
            Err(e) => {
                let is_locked = e.code == "error.wallet.locked"
                    || e.code == "error.auth.sessionTimeout"
                    || e.message.to_lowercase().contains("locked")
                    || e.message.to_lowercase().contains("session");
                if !is_locked && !lifecycle.backup_dirty {
                    let _ = state.mutate_internal_lifecycle(service, pw, |lc| {
                        lc.backup_dirty = true;
                    });
                }
                Ok(Err(e))
            }
        }
    })?;

    let Some(inner_res) = sync_res else {
        let mut dto = compute_backup_status_dto(&security_policy, &lifecycle, has_own_sync);
        dto.status = "locked".to_string();
        return Ok(dto);
    };

    match inner_res {
        Ok((summary, updated_lc)) => {
            if let Some(updated) = updated_lc {
                lifecycle = updated;
            }
            let mut dto = compute_backup_status_dto(&security_policy, &lifecycle, has_own_sync);
            dto.changed_blobs = Some(summary.changed_blobs);
            Ok(dto)
        }
        Err(e) => {
            let is_locked = e.code == "error.wallet.locked"
                || e.code == "error.auth.sessionTimeout"
                || e.message.to_lowercase().contains("locked")
                || e.message.to_lowercase().contains("session");
            if is_locked {
                let mut dto = compute_backup_status_dto(&security_policy, &lifecycle, has_own_sync);
                dto.status = "locked".to_string();
                Ok(dto)
            } else {
                Err(e)
            }
        }
    }
}

struct DeltaMergeError {
    message: String,
    is_base_mismatch: bool,
}

fn merge_backup_delta_into_base_classified(
    base: &mut PortableBackupContainer,
    delta: &BackupDeltaContainer,
) -> Result<(), DeltaMergeError> {
    if base.container_format != BACKUP_CONTAINER_FORMAT_V1 {
        return Err(DeltaMergeError {
            message: format!(
                "Unsupported base backup container format: {}",
                base.container_format
            ),
            is_base_mismatch: false,
        });
    }
    if delta.container_format != BACKUP_DELTA_FORMAT_V1 {
        return Err(DeltaMergeError {
            message: format!(
                "Unsupported backup delta container format: {}",
                delta.container_format
            ),
            is_base_mismatch: false,
        });
    }
    let base_manifest_bytes =
        human_money_core::hex::decode(&base.manifest_hex).map_err(|e| DeltaMergeError {
            message: format!("Invalid base manifest hex: {}", e),
            is_base_mismatch: false,
        })?;
    let actual_sha256 = sha256_hex(&base_manifest_bytes);
    if actual_sha256 != delta.base_manifest_sha256 {
        return Err(DeltaMergeError {
            message: format!(
                "Backup delta base mismatch (expected {}, got {})",
                delta.base_manifest_sha256, actual_sha256
            ),
            is_base_mismatch: true,
        });
    }

    base.manifest_hex = delta.manifest_hex.clone();
    base.created_at = delta.created_at.clone();
    for del_name in &delta.delete_blobs {
        base.blobs_hex.remove(del_name);
    }
    for (name, hex_data) in &delta.put_blobs_hex {
        base.blobs_hex.insert(name.clone(), hex_data.clone());
    }
    base.custom_standards = delta.custom_standards.clone();
    Ok(())
}

#[cfg(test)]
pub(crate) fn merge_backup_delta_into_base(
    base: &mut PortableBackupContainer,
    delta: &BackupDeltaContainer,
) -> Result<(), String> {
    merge_backup_delta_into_base_classified(base, delta).map_err(|e| e.message)
}

pub(crate) enum RemoteBackupFetchOutcome {
    Ready(PortableBackupContainer),
    BaseReadyWithUnreadableDelta {
        base: PortableBackupContainer,
        delta_error: String,
        is_base_mismatch: bool,
    },
    UnsupportedFutureFormat(String),
    UnreadableLegacyOrCorrupt(String),
    TransientFailure(String),
}

fn classify_slot_open_error(
    err: humoco_market::MarketError,
    ctx: &str,
) -> RemoteBackupFetchOutcome {
    match err {
        humoco_market::MarketError::UnsupportedFutureFormat {
            component,
            found,
            max_supported,
        } => RemoteBackupFetchOutcome::UnsupportedFutureFormat(format!(
            "{} uses unsupported {} format v{} (max supported v{})",
            ctx, component, found, max_supported
        )),
        other => RemoteBackupFetchOutcome::UnreadableLegacyOrCorrupt(format!(
            "Failed to open {}: {}",
            ctx, other
        )),
    }
}

async fn fetch_backup_pair_once(
    client: &reqwest::Client,
    read_url: &str,
    pubkey_hex: &str,
    master_seed: &[u8; 32],
    expected_etags: Option<(Option<&str>, Option<&str>)>,
) -> RemoteBackupFetchOutcome {
    let (base_res, delta_res) = tokio::join!(
        crate::sync_client::get_slot(client, read_url, pubkey_hex, "backup", None),
        crate::sync_client::get_slot(client, read_url, pubkey_hex, "backup_delta", None),
    );

    let base_slot_bytes = match base_res {
        Ok(crate::sync_client::SlotFetchResult::Modified { bytes, .. }) => bytes,
        Ok(crate::sync_client::SlotFetchResult::NotFound)
        | Ok(crate::sync_client::SlotFetchResult::NotModified) => {
            return RemoteBackupFetchOutcome::TransientFailure(format!(
                "Remote backup base slot on {} disappeared or returned NotModified unexpectedly",
                read_url
            ));
        }
        Err(e) => {
            return RemoteBackupFetchOutcome::TransientFailure(format!(
                "Failed to fetch backup base from {}: {}",
                read_url, e
            ));
        }
    };

    let delta_slot_bytes_opt = match delta_res {
        Ok(crate::sync_client::SlotFetchResult::Modified { bytes, .. }) => Some(bytes),
        Ok(crate::sync_client::SlotFetchResult::NotFound) => None,
        Ok(crate::sync_client::SlotFetchResult::NotModified) => {
            return RemoteBackupFetchOutcome::TransientFailure(format!(
                "Unexpected NotModified on backup_delta fetch from {}",
                read_url
            ));
        }
        Err(e) => {
            return RemoteBackupFetchOutcome::TransientFailure(format!(
                "Failed to fetch backup_delta from {}: {}",
                read_url, e
            ));
        }
    };

    if let Some((exp_base_opt, exp_delta_opt)) = expected_etags {
        let actual_base_sha = sha256_hex(&base_slot_bytes);
        if exp_base_opt != Some(actual_base_sha.as_str()) {
            return RemoteBackupFetchOutcome::TransientFailure(format!(
                "Remote backup base ETag drifted during GET on {}",
                read_url
            ));
        }
        let actual_delta_sha = delta_slot_bytes_opt.as_deref().map(sha256_hex);
        if exp_delta_opt != actual_delta_sha.as_deref() {
            return RemoteBackupFetchOutcome::TransientFailure(format!(
                "Remote backup_delta ETag drifted during GET on {}",
                read_url
            ));
        }
    }

    let unpadded_base =
        match humoco_market::open_backup_slot_bytes(&base_slot_bytes, master_seed, "backup") {
            Ok(bytes) => bytes,
            Err(e) => return classify_slot_open_error(e, "backup slot"),
        };
    let mut base_container = match parse_portable_backup_container(&unpadded_base) {
        Ok(c) => c,
        Err(e) => {
            return RemoteBackupFetchOutcome::UnreadableLegacyOrCorrupt(format!(
                "Unreadable backup container on {}: {}",
                read_url, e.message
            ));
        }
    };
    if human_money_core::hex::decode(&base_container.manifest_hex).is_err() {
        return RemoteBackupFetchOutcome::UnreadableLegacyOrCorrupt(format!(
            "Invalid backup manifest hex on {}",
            read_url
        ));
    }

    if let Some(delta_slot_bytes) = delta_slot_bytes_opt {
        let unpadded_delta = match humoco_market::open_backup_slot_bytes(
            &delta_slot_bytes,
            master_seed,
            "backup_delta",
        ) {
            Ok(bytes) => bytes,
            Err(e @ humoco_market::MarketError::UnsupportedFutureFormat { .. }) => {
                return classify_slot_open_error(e, "backup_delta slot");
            }
            Err(e) => {
                return RemoteBackupFetchOutcome::BaseReadyWithUnreadableDelta {
                    base: base_container,
                    delta_error: format!("Failed to open backup_delta slot: {}", e),
                    is_base_mismatch: false,
                };
            }
        };
        let delta_container: BackupDeltaContainer = match serde_json::from_slice(&unpadded_delta) {
            Ok(d) => d,
            Err(e) => {
                return RemoteBackupFetchOutcome::BaseReadyWithUnreadableDelta {
                    base: base_container,
                    delta_error: format!(
                        "Unreadable backup_delta container on {}: {}",
                        read_url, e
                    ),
                    is_base_mismatch: false,
                };
            }
        };
        if let Err(e) =
            merge_backup_delta_into_base_classified(&mut base_container, &delta_container)
        {
            return RemoteBackupFetchOutcome::BaseReadyWithUnreadableDelta {
                base: base_container,
                delta_error: format!(
                    "Failed to merge backup_delta on {}: {}",
                    read_url, e.message
                ),
                is_base_mismatch: e.is_base_mismatch,
            };
        }
    }

    RemoteBackupFetchOutcome::Ready(base_container)
}

pub(crate) async fn fetch_and_merge_backup_slot_strict(
    client: &reqwest::Client,
    read_url: &str,
    pubkey_hex: &str,
    master_seed: &[u8; 32],
    expected_etags: Option<(Option<&str>, Option<&str>)>,
) -> RemoteBackupFetchOutcome {
    let first =
        fetch_backup_pair_once(client, read_url, pubkey_hex, master_seed, expected_etags).await;
    if matches!(
        first,
        RemoteBackupFetchOutcome::BaseReadyWithUnreadableDelta {
            is_base_mismatch: true,
            ..
        }
    ) {
        let second =
            fetch_backup_pair_once(client, read_url, pubkey_hex, master_seed, expected_etags).await;
        if expected_etags.is_none() {
            if let RemoteBackupFetchOutcome::BaseReadyWithUnreadableDelta {
                base,
                delta_error,
                is_base_mismatch: true,
            } = second
            {
                log::warn!(
                    "Ignoring orphaned backup_delta from {} during restore probe: {}",
                    read_url,
                    delta_error
                );
                return RemoteBackupFetchOutcome::Ready(base);
            }
        }
        return second;
    }
    first
}

pub(super) struct AuthorizedBackupTarget {
    desc: humoco_market::DropDescriptor,
    norm_write_url: String,
    cap_pubkey: String,
    remote_base_etag: Option<String>,
    remote_delta_etag: Option<String>,
    ttl_days: Option<u32>,
    effective_base_max_bytes: usize,
    effective_delta_max_bytes: usize,
    delta_authorized: bool,
}

pub(super) fn target_can_use_delta(
    target: &AuthorizedBackupTarget,
    state: &crate::state::StoredBackupSyncState,
    delta_len: usize,
    now_secs: u64,
    force_base_urls: &std::collections::HashSet<String>,
) -> bool {
    if !target.delta_authorized || force_base_urls.contains(&target.norm_write_url) {
        return false;
    }
    if delta_len > target.effective_delta_max_bytes {
        return false;
    }
    let Some(cur_sha) = state.base_manifest_sha256.as_deref() else {
        return false;
    };
    let Some(m) = state.mirrors_by_write_url.get(&target.norm_write_url) else {
        return false;
    };
    if m.base_manifest_sha256 != cur_sha {
        return false;
    }
    if target.remote_base_etag.is_none() {
        return false;
    }
    if m.base_slot_etag
        .as_ref()
        .is_some_and(|exp| target.remote_base_etag.as_deref() != Some(exp.as_str()))
    {
        return false;
    }
    if m.delta_slot_etag != target.remote_delta_etag {
        return false;
    }
    let max_delta_age_secs = target
        .ttl_days
        .or_else(|| m.last_known_ttl_days.and_then(|d| u32::try_from(d).ok()))
        .filter(|&d| d > 0)
        .map(|d| BACKUP_BASE_TTL_SECS.min(u64::from((d / 2).max(1)) * 86_400))
        .unwrap_or(BACKUP_BASE_TTL_SECS);
    if now_secs.saturating_sub(m.base_uploaded_at) >= max_delta_age_secs {
        return false;
    }
    delta_len <= m.base_padded_bytes / 2
}

pub async fn sync_backup_impl(
    password: Option<String>,
    is_wifi: Option<bool>,
    state: &AppState,
    app: &tauri::AppHandle,
) -> Result<FrontendBackupSyncResult, FrontendError> {
    let custom_standards = collect_custom_standards(app);
    sync_backup_with_standards_impl(password, is_wifi, custom_standards, state).await
}

struct BackupSyncReady {
    security_policy: crate::settings::SecurityPolicy,
    my_ed_sk: ed25519_dalek::SigningKey,
    master_seed: zeroize::Zeroizing<[u8; 32]>,
    own_admin_opt: Option<crate::state::StoredSyncAdmin>,
}

enum BackupSyncPrep {
    Disabled,
    SkipWifi,
    Ready(Box<BackupSyncReady>),
}

struct PreflightBackupContext {
    backup_sync_state: crate::state::StoredBackupSyncState,
    preflight_epoch: u32,
    preflight_tx_nonce: u64,
    probe_lock_pubs: HashMap<String, String>,
}

struct MirrorInspectionOutcome {
    errors: Vec<String>,
    skip_urls: std::collections::HashSet<String>,
    force_base_urls: std::collections::HashSet<String>,
    mirror_anomalies: HashMap<String, crate::settings::WalletSyncAlert>,
    pending_sync_alert: Option<crate::settings::WalletSyncAlert>,
    early_abort: Option<FrontendBackupSyncResult>,
}

struct PreparedBackupPayloads {
    base_manifest_bytes: Option<Vec<u8>>,
    base_manifest_sha256: Option<String>,
    base_padded_bytes: Option<Vec<u8>>,
    delta_padded_opt: Option<Vec<u8>>,
    local_epoch: u32,
    local_tx_nonce: u64,
    local_seal_hash: String,
    pending_seal_hash: Option<String>,
}

struct BackupUploadStats {
    uploaded_to: usize,
    last_uploaded_bytes: usize,
    base_uploaded_any: bool,
    state_dirty: bool,
    max_retry_after_secs: Option<u64>,
    errors: Vec<String>,
}

fn load_backup_sync_prep(
    state: &AppState,
    session: &crate::session::SessionToken,
    pw: Option<&str>,
    is_wifi: Option<bool>,
) -> Result<BackupSyncPrep, FrontendError> {
    state.with_session_required(
        session,
        "Active wallet session changed before starting backup sync",
        |service| {
            let security_policy = state
                .get_or_load_security_policy(service, pw)
                .map_err(FrontendError::from)?;
            if !security_policy.sync_backup_enabled {
                return Ok(BackupSyncPrep::Disabled);
            }
            let ui_prefs = state
                .get_or_load_ui_preferences(service, pw)
                .map_err(FrontendError::from)?;
            if ui_prefs.market_poll_wifi_only && is_wifi == Some(false) {
                return Ok(BackupSyncPrep::SkipWifi);
            }
            if service
                .get_seal_lock_reason(pw)
                .map_err(FrontendError::from)?
                .is_some()
            {
                return Err(FrontendError::from(
                    "Wallet is locked due to a seal conflict; sync backup upload aborted."
                        .to_string(),
                ));
            }
            let my_ed_sk = service
                .with_wallet_and_identity(|_w, id| id.signing_key.clone())
                .map_err(FrontendError::from)?;
            let master_seed = zeroize::Zeroizing::new(my_ed_sk.to_bytes());
            let own_admin_opt =
                crate::services::sync_engine::admin::load_stored_sync_admin_opt(service, pw)?;
            Ok(BackupSyncPrep::Ready(Box::new(BackupSyncReady {
                security_policy,
                my_ed_sk,
                master_seed,
                own_admin_opt,
            })))
        },
    )
}

async fn discover_authorized_backup_targets(
    state: &AppState,
    probe_client: &reqwest::Client,
    candidate_targets: Vec<humoco_market::DropDescriptor>,
    master_seed: &[u8; 32],
    my_ed_sk: &ed25519_dalek::SigningKey,
) -> (Vec<AuthorizedBackupTarget>, Vec<String>, Option<u64>) {
    let mut authorized_targets = Vec::new();
    let mut probe_errors = Vec::new();
    let mut max_retry_after_secs: Option<u64> = None;
    for sync_desc in candidate_targets {
        let cap_pubkey =
            match DropChannelSigner::new(master_seed, my_ed_sk, &sync_desc).derive_slot_pubkey() {
                Ok(pk) => pk,
                Err(_) => continue,
            };

        if state.is_origin_cooling_down(&sync_desc.write_url, std::time::Instant::now()) {
            probe_errors.push(format!(
                "Backup probe for {} deferred: server origin cooling down after HTTP 429",
                sync_desc.write_url
            ));
            continue;
        }
        if state.is_origin_channel_write_unauthorized(
            &sync_desc.write_url,
            "backup",
            std::time::Instant::now(),
        ) {
            probe_errors.push(format!(
                "Backup probe for {} deferred: backup channel unauthorized (HTTP 403)",
                sync_desc.write_url
            ));
            continue;
        }

        match crate::sync_client::head_slot_capability(
            probe_client,
            &sync_desc.write_url,
            &cap_pubkey,
            "backup",
        )
        .await
        {
            Ok(cap) => {
                if cap.authorized {
                    state.clear_write_unauthorized_channel(&sync_desc.write_url, "backup");
                    let (delta_authorized, remote_delta_etag, effective_delta_max_bytes) =
                        match crate::sync_client::head_slot_capability(
                            probe_client,
                            &sync_desc.write_url,
                            &cap_pubkey,
                            "backup_delta",
                        )
                        .await
                        {
                            Ok(dcap) => {
                                if dcap.authorized {
                                    state.clear_write_unauthorized_channel(
                                        &sync_desc.write_url,
                                        "backup_delta",
                                    );
                                }
                                (
                                    dcap.authorized,
                                    if dcap.authorized {
                                        dcap.slot_etag
                                    } else {
                                        None
                                    },
                                    dcap.max_bytes
                                        .filter(|&v| v > 0)
                                        .unwrap_or(humoco_market::DROP_BACKUP_DELTA_MAX_BYTES),
                                )
                            }
                            Err(err) => {
                                state.record_origin_cooldown_for_sync_error(
                                    &sync_desc.write_url,
                                    &err,
                                );
                                if let Some(secs) = err.retry_after_secs() {
                                    max_retry_after_secs = Some(
                                        max_retry_after_secs.map_or(secs, |prev| prev.max(secs)),
                                    );
                                }
                                probe_errors.push(format!(
                                    "Backup delta capability probe failed for {}: {}",
                                    sync_desc.write_url, err
                                ));
                                continue;
                            }
                        };
                    let norm_write_url = normalize_sync_url(&sync_desc.write_url);
                    authorized_targets.push(AuthorizedBackupTarget {
                        desc: sync_desc,
                        norm_write_url,
                        cap_pubkey,
                        remote_base_etag: cap.slot_etag,
                        remote_delta_etag,
                        ttl_days: cap.ttl_days,
                        effective_base_max_bytes: cap
                            .max_bytes
                            .filter(|&v| v > 0)
                            .unwrap_or(humoco_market::DROP_BACKUP_MAX_BYTES),
                        effective_delta_max_bytes,
                        delta_authorized,
                    });
                    if authorized_targets.len() >= humoco_market::MAX_CARD_DROPS {
                        break;
                    }
                }
            }
            Err(err) => {
                state.record_origin_cooldown_for_sync_error(&sync_desc.write_url, &err);
                if let Some(secs) = err.retry_after_secs() {
                    max_retry_after_secs =
                        Some(max_retry_after_secs.map_or(secs, |prev| prev.max(secs)));
                }
                probe_errors.push(format!(
                    "Backup capability probe failed for {}: {}",
                    sync_desc.write_url, err
                ));
            }
        }
    }
    (authorized_targets, probe_errors, max_retry_after_secs)
}

fn load_preflight_backup_context(
    state: &AppState,
    session: &crate::session::SessionToken,
    pw: Option<&str>,
) -> Result<PreflightBackupContext, FrontendError> {
    state.with_session_required(
        session,
        "Active wallet session changed before preparing backup upload",
        |service| {
            let current_seal = service.get_current_seal().map_err(FrontendError::from)?;
            let (local_epoch, local_tx_nonce) = match current_seal {
                Some(s) => (s.payload.epoch, s.payload.tx_nonce),
                None => (0, 0),
            };
            let mut stored_state = crate::state::load_store_or_default(
                service,
                crate::state::STORE_BACKUP_SYNC_STATE,
                pw,
            )
            .map_err(FrontendError::from)?;
            // Normalize mirror keys consistently to canonical normalized write_url.
            let mut normalized_mirrors = std::collections::BTreeMap::new();
            for (raw_url, mirror) in std::mem::take(&mut stored_state.mirrors_by_write_url) {
                normalized_mirrors.insert(normalize_sync_url(&raw_url), mirror);
            }
            stored_state.mirrors_by_write_url = normalized_mirrors;

            let lc = state
                .get_or_load_internal_lifecycle(service, pw)
                .map_err(FrontendError::from)?;
            let mut lock_pubs = HashMap::new();
            for probe in lc.l2_probe_cache.values() {
                if !probe.delegation_valid {
                    continue;
                }
                let norm_write = normalize_sync_url(&probe.write_url);
                let lp = probe.lock_pub.trim().to_ascii_lowercase();
                if !norm_write.is_empty() && !lp.is_empty() {
                    lock_pubs.insert(norm_write, lp);
                }
            }
            Ok(PreflightBackupContext {
                backup_sync_state: stored_state,
                preflight_epoch: local_epoch,
                preflight_tx_nonce: local_tx_nonce,
                probe_lock_pubs: lock_pubs,
            })
        },
    )
}

#[allow(clippy::too_many_arguments)]
async fn inspect_remote_mirrors_for_anomalies(
    state: &AppState,
    session: &crate::session::SessionToken,
    pw: Option<&str>,
    probe_client: &reqwest::Client,
    authorized_targets: &[AuthorizedBackupTarget],
    master_seed: &[u8; 32],
    backup_sync_state: &crate::state::StoredBackupSyncState,
    preflight_epoch: u32,
    preflight_tx_nonce: u64,
    preflight_now_secs: u64,
) -> Result<MirrorInspectionOutcome, FrontendError> {
    let mut errors = Vec::new();
    let mut skip_urls = std::collections::HashSet::new();
    let mut force_base_urls = std::collections::HashSet::new();
    let mut mirror_anomalies: HashMap<String, crate::settings::WalletSyncAlert> = HashMap::new();
    let mut pending_sync_alert: Option<crate::settings::WalletSyncAlert> = None;

    for target in authorized_targets {
        let mirror_opt = backup_sync_state
            .mirrors_by_write_url
            .get(&target.norm_write_url)
            .cloned();
        let fast_path_match = target.remote_base_etag.is_some()
            && mirror_opt.as_ref().is_some_and(|m| {
                m.base_slot_etag == target.remote_base_etag
                    && m.delta_slot_etag == target.remote_delta_etag
            });
        if fast_path_match {
            continue;
        }

        if target.remote_base_etag.is_some() {
            let container = match fetch_and_merge_backup_slot_strict(
                probe_client,
                &target.desc.read_url,
                &target.cap_pubkey,
                master_seed,
                Some((
                    target.remote_base_etag.as_deref(),
                    target.remote_delta_etag.as_deref(),
                )),
            )
            .await
            {
                RemoteBackupFetchOutcome::Ready(c) => c,
                RemoteBackupFetchOutcome::BaseReadyWithUnreadableDelta {
                    base,
                    delta_error,
                    ..
                } => {
                    // Corrupt/mismatched delta triggers a fresh CAS base upload, while STILL
                    // running full seal inspection against the valid base container below.
                    log::warn!(
                        "Ignoring unreadable/orphaned backup_delta on {} and scheduling fresh CAS base upload: {}",
                        target.desc.write_url,
                        delta_error
                    );
                    force_base_urls.insert(target.norm_write_url.clone());
                    base
                }
                RemoteBackupFetchOutcome::UnsupportedFutureFormat(msg) => {
                    skip_urls.insert(target.norm_write_url.clone());
                    errors.push(format!(
                        "Inspection stopped for {}: {}",
                        target.desc.write_url, msg
                    ));
                    continue;
                }
                RemoteBackupFetchOutcome::TransientFailure(msg) => {
                    skip_urls.insert(target.norm_write_url.clone());
                    errors.push(format!(
                        "Inspection skipped for {}: {}",
                        target.desc.write_url, msg
                    ));
                    continue;
                }
                RemoteBackupFetchOutcome::UnreadableLegacyOrCorrupt(msg) => {
                    // Fail-closed != deadlock on own slot: never merge legacy/unreadable
                    // remote slot bytes, and force a fresh CAS overwrite instead of blocking.
                    log::warn!(
                        "Replacing unreadable/legacy backup slot on {} cleanly via CAS base upload: {}",
                        target.desc.write_url,
                        msg
                    );
                    force_base_urls.insert(target.norm_write_url.clone());
                    continue;
                }
            };
            let Ok(manifest_bytes) = human_money_core::hex::decode(&container.manifest_hex) else {
                log::warn!(
                    "Replacing backup slot with invalid manifest hex on {} via CAS base upload",
                    target.desc.write_url
                );
                force_base_urls.insert(target.norm_write_url.clone());
                continue;
            };

            let inspect_res = state.with_session_required(
                session,
                "Active wallet session changed during backup inspection",
                |service| {
                    Ok(service.inspect_mnemonic_backup_with_unlocked_identity(&manifest_bytes))
                },
            )?;
            let report = match inspect_res {
                Ok(r) => r,
                Err(err) => {
                    skip_urls.insert(target.norm_write_url.clone());
                    errors.push(format!(
                        "Inspection failed for {}: {}",
                        target.desc.write_url, err
                    ));
                    continue;
                }
            };

            match report.sync_state {
                Some(human_money_core::SealSyncState::RemoteIsNewer)
                | Some(human_money_core::SealSyncState::ForkDetected) => {
                    let is_fork = matches!(
                        report.sync_state,
                        Some(human_money_core::SealSyncState::ForkDetected)
                    );
                    let alert = crate::settings::WalletSyncAlert {
                        kind: if is_fork {
                            "fork_detected".to_string()
                        } else {
                            "stale_local_backup".to_string()
                        },
                        mirror_write_url: target.desc.write_url.clone(),
                        remote_epoch: Some(report.manifest.seal.payload.epoch),
                        remote_tx_nonce: Some(report.manifest.seal.payload.tx_nonce),
                        local_epoch: preflight_epoch,
                        local_tx_nonce: preflight_tx_nonce,
                        detected_at: Utc::now().to_rfc3339(),
                        has_signed_ack_proof: mirror_opt
                            .as_ref()
                            .and_then(|m| m.last_slot_ack.as_ref())
                            .is_some(),
                    };
                    if is_fork {
                        state.with_session_required(
                            session,
                            "Active wallet session changed while persisting fork lock",
                            |service| {
                                service
                                    .persist_seal_lock_reason(
                                        human_money_core::models::seal::SealLockReason::ForkDetected,
                                        pw,
                                    )
                                    .map_err(|err| {
                                        log::error!(
                                            "Failed to persist ForkDetected seal lock reason during backup sync: {}",
                                            err
                                        );
                                        FrontendError::from(err)
                                    })
                            },
                        )?;
                    }
                    let alert_clone = alert.clone();
                    if let Err(err) =
                        state.mutate_internal_lifecycle_for_session(session, pw, |lc| {
                            lc.pending_restore_l2_reconciliation = true;
                            lc.wallet_sync_alert = Some(alert_clone);
                            true
                        })
                    {
                        log::error!(
                            "Failed to persist wallet sync fork/stale alert: {}",
                            err.message
                        );
                        return Err(err);
                    }
                    return Ok(MirrorInspectionOutcome {
                        errors,
                        skip_urls,
                        force_base_urls,
                        mirror_anomalies,
                        pending_sync_alert,
                        early_abort: Some(FrontendBackupSyncResult {
                            uploaded_to: 0,
                            authorized_targets: authorized_targets.len(),
                            padded_bytes: 0,
                            timestamp: None,
                            errors: vec![if is_fork {
                                format!(
                                    "FORK_DETECTED: Conflicting wallet state detected on {}",
                                    target.desc.write_url
                                )
                            } else {
                                format!(
                                    "STALE_LOCAL_BACKUP: Newer backup state (epoch {}, nonce {}) exists on {}",
                                    report.manifest.seal.payload.epoch,
                                    report.manifest.seal.payload.tx_nonce,
                                    target.desc.write_url
                                )
                            }],
                            retry_after_secs: None,
                            skipped_wifi_only: false,
                        }),
                    });
                }
                _ => {}
            }

            if let Some(ref m) = mirror_opt {
                if (
                    report.manifest.seal.payload.epoch,
                    report.manifest.seal.payload.tx_nonce,
                ) < (m.last_synced_epoch, m.last_synced_tx_nonce)
                {
                    let alert = crate::settings::WalletSyncAlert {
                        kind: "server_rollback".to_string(),
                        mirror_write_url: target.desc.write_url.clone(),
                        remote_epoch: Some(report.manifest.seal.payload.epoch),
                        remote_tx_nonce: Some(report.manifest.seal.payload.tx_nonce),
                        local_epoch: m.last_synced_epoch,
                        local_tx_nonce: m.last_synced_tx_nonce,
                        detected_at: Utc::now().to_rfc3339(),
                        has_signed_ack_proof: m.last_slot_ack.is_some(),
                    };
                    force_base_urls.insert(target.norm_write_url.clone());
                    mirror_anomalies.insert(target.norm_write_url.clone(), alert.clone());
                    pending_sync_alert = Some(alert);
                }
            }
        } else if let Some(ref m) = mirror_opt {
            if m.base_uploaded_at > 0 {
                let ttl_days_eff = target.ttl_days.map(u64::from).or(m.last_known_ttl_days);
                let ttl_secs = ttl_days_eff
                    .filter(|&d| d > 0)
                    .map(|d| d.saturating_mul(86_400));
                let within_ttl = match ttl_secs {
                    None => true,
                    Some(secs) => {
                        preflight_now_secs
                            .saturating_sub(m.base_uploaded_at)
                            .saturating_add(3600)
                            < secs
                    }
                };
                if within_ttl {
                    let alert = crate::settings::WalletSyncAlert {
                        kind: "unexpected_data_loss".to_string(),
                        mirror_write_url: target.desc.write_url.clone(),
                        remote_epoch: None,
                        remote_tx_nonce: None,
                        local_epoch: m.last_synced_epoch,
                        local_tx_nonce: m.last_synced_tx_nonce,
                        detected_at: Utc::now().to_rfc3339(),
                        has_signed_ack_proof: m.last_slot_ack.is_some(),
                    };
                    mirror_anomalies.insert(target.norm_write_url.clone(), alert.clone());
                    pending_sync_alert = Some(alert);
                }
            }
        }
    }

    Ok(MirrorInspectionOutcome {
        errors,
        skip_urls,
        force_base_urls,
        mirror_anomalies,
        pending_sync_alert,
        early_abort: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn prepare_backup_payloads(
    state: &AppState,
    session: &crate::session::SessionToken,
    pw: Option<&str>,
    master_seed: &[u8; 32],
    custom_standards: HashMap<String, String>,
    authorized_targets: &[AuthorizedBackupTarget],
    backup_sync_state: &crate::state::StoredBackupSyncState,
    inspection: &MirrorInspectionOutcome,
    preflight_now_secs: u64,
    max_base_bytes: usize,
    max_delta_bytes: usize,
) -> Result<PreparedBackupPayloads, FrontendError> {
    state.with_session_required(
        session,
        "Active wallet session changed before creating backup payload",
        |service| {
            // Pin current seal hash BEFORE creating/uploading backup payloads (M1 crash safety)
            super::local_io::pin_current_seal_for_backup(service, pw)?;
            let current_seal = service.get_current_seal().map_err(FrontendError::from)?;
            let (local_epoch, local_tx_nonce, local_seal_hash, pending_seal_hash) =
                match current_seal {
                    Some(seal) => {
                        let hash_opt = seal.compute_hash().ok();
                        let hash_str = hash_opt.clone().unwrap_or_default();
                        (
                            seal.payload.epoch,
                            seal.payload.tx_nonce,
                            hash_str,
                            hash_opt,
                        )
                    }
                    None => (0, 0, String::new(), None),
                };

            // Try building a delta against the stored Base manifest (if one exists)
            let delta_attempt = if let (Some(prev_manifest), Some(prev_sha256)) = (
                backup_sync_state.base_manifest_bytes.as_deref(),
                backup_sync_state.base_manifest_sha256.as_deref(),
            ) {
                match service.create_differential_backup(
                    Some(prev_manifest),
                    BackupProtection::MnemonicOnly,
                    pw,
                ) {
                    Ok(diff) => {
                        let put_blobs_hex = encode_blobs_hex(diff.put_blobs);
                        let delta_container = BackupDeltaContainer {
                            container_format: BACKUP_DELTA_FORMAT_V1.to_string(),
                            created_at: Utc::now().to_rfc3339(),
                            base_manifest_sha256: prev_sha256.to_string(),
                            manifest_hex: human_money_core::hex::encode(
                                &diff.encrypted_manifest_bytes,
                            ),
                            put_blobs_hex,
                            delete_blobs: diff.delete_blobs,
                            custom_standards: custom_standards.clone(),
                        };
                        serde_json::to_vec(&delta_container).ok().and_then(|bytes| {
                            humoco_market::seal_backup_slot_bytes(
                                &bytes,
                                max_delta_bytes,
                                master_seed,
                                "backup_delta",
                            )
                            .ok()
                        })
                    }
                    Err(e) => return Err(FrontendError::from(e)),
                }
            } else {
                None
            };

            // Determine if any mirror needs a fresh Base (or if Delta grew too large)
            let any_mirror_needs_base = authorized_targets
                .iter()
                .filter(|t| !inspection.skip_urls.contains(&t.norm_write_url))
                .any(|target| {
                    !delta_attempt.as_ref().is_some_and(|d| {
                        target_can_use_delta(
                            target,
                            backup_sync_state,
                            d.len(),
                            preflight_now_secs,
                            &inspection.force_base_urls,
                        )
                    })
                });

            let (base_manifest_bytes, base_manifest_sha256, base_padded_bytes) =
                if any_mirror_needs_base {
                    let diff = service
                        .create_differential_backup(None, BackupProtection::MnemonicOnly, pw)
                        .map_err(FrontendError::from)?;
                    let blobs_hex = encode_blobs_hex(diff.put_blobs);
                    let container = PortableBackupContainer {
                        container_format: BACKUP_CONTAINER_FORMAT_V1.to_string(),
                        created_at: Utc::now().to_rfc3339(),
                        manifest_hex: human_money_core::hex::encode(&diff.encrypted_manifest_bytes),
                        blobs_hex,
                        custom_standards,
                    };
                    let container_bytes = serde_json::to_vec(&container).map_err(|e| {
                        FrontendError::from(format!("Failed to serialize backup container: {}", e))
                    })?;
                    let padded = humoco_market::seal_backup_slot_bytes(
                        &container_bytes,
                        max_base_bytes,
                        master_seed,
                        "backup",
                    )
                    .map_err(|e| FrontendError::from(e.to_string()))?;
                    let sha = sha256_hex(&diff.encrypted_manifest_bytes);
                    (Some(diff.encrypted_manifest_bytes), Some(sha), Some(padded))
                } else {
                    (None, None, None)
                };

            Ok(PreparedBackupPayloads {
                base_manifest_bytes,
                base_manifest_sha256,
                base_padded_bytes,
                delta_padded_opt: delta_attempt,
                local_epoch,
                local_tx_nonce,
                local_seal_hash,
                pending_seal_hash,
            })
        },
    )
}

#[allow(clippy::too_many_arguments)]
async fn upload_backup_to_target(
    state: &AppState,
    client: &reqwest::Client,
    target: AuthorizedBackupTarget,
    prep: &BackupSyncReady,
    payloads: &PreparedBackupPayloads,
    inspection: &MirrorInspectionOutcome,
    probe_lock_pubs: &HashMap<String, String>,
    backup_sync_state: &mut crate::state::StoredBackupSyncState,
    stats: &mut BackupUploadStats,
) {
    if inspection.skip_urls.contains(&target.norm_write_url) {
        return;
    }
    if state.is_origin_cooling_down(&target.desc.write_url, std::time::Instant::now()) {
        stats.errors.push(format!(
            "Upload to {} deferred: server origin cooling down after HTTP 429",
            target.desc.write_url
        ));
        return;
    }
    let upload_now_secs = crate::sync_client::current_unix_timestamp();
    let can_use_delta = payloads.delta_padded_opt.as_ref().is_some_and(|d| {
        target_can_use_delta(
            &target,
            backup_sync_state,
            d.len(),
            upload_now_secs,
            &inspection.force_base_urls,
        )
    }) && (payloads.base_padded_bytes.is_none()
        || payloads
            .base_padded_bytes
            .as_ref()
            .is_some_and(|b| b.len() > target.effective_base_max_bytes));

    let (upload_channel, upload_bytes, is_delta_upload, if_match_val, if_companion_match, ch_limit) =
        if can_use_delta {
            (
                "backup_delta",
                payloads.delta_padded_opt.as_ref().expect("checked above"),
                true,
                target.remote_delta_etag.as_deref().unwrap_or("none"),
                target.remote_base_etag.as_deref(),
                target.effective_delta_max_bytes,
            )
        } else if let Some(ref base_bytes) = payloads.base_padded_bytes {
            (
                "backup",
                base_bytes,
                false,
                target.remote_base_etag.as_deref().unwrap_or("none"),
                Some(target.remote_delta_etag.as_deref().unwrap_or("none")),
                target.effective_base_max_bytes,
            )
        } else {
            return;
        };

    if state.is_origin_channel_write_unauthorized(
        &target.desc.write_url,
        upload_channel,
        std::time::Instant::now(),
    ) {
        stats.errors.push(format!(
            "Upload to {} deferred: {} channel unauthorized (HTTP 403)",
            target.desc.write_url, upload_channel
        ));
        return;
    }

    if upload_bytes.len() > ch_limit {
        stats.errors.push(format!(
            "Upload to {} skipped: {} size {} exceeds channel limit {}",
            target.desc.write_url,
            upload_channel,
            upload_bytes.len(),
            ch_limit
        ));
        return;
    }

    let signer = DropChannelSigner::new(&prep.master_seed, &prep.my_ed_sk, &target.desc);
    let nonce = crate::sync_client::generate_sync_nonce();
    let signed_res =
        signer.sign_request("PUT", upload_channel, upload_now_secs, &nonce, upload_bytes);

    match signed_res {
        Ok(signed) => {
            match crate::sync_client::put_slot_with_companion(
                client,
                &target.desc.write_url,
                &signed,
                upload_channel,
                upload_bytes,
                Some(if_match_val),
                if_companion_match,
            )
            .await
            {
                Ok(crate::sync_client::PutSlotOutcome::Saved {
                    etag,
                    slot_ack,
                    companion_cleared,
                }) => {
                    state.update_sync_quota_exceeded(&target.desc.write_url, upload_channel, false);
                    state.clear_write_unauthorized_channel(&target.desc.write_url, upload_channel);
                    stats.uploaded_to += 1;
                    stats.last_uploaded_bytes = stats.last_uploaded_bytes.max(upload_bytes.len());
                    stats.state_dirty = true;
                    let normalized_etag = etag
                        .map(|e| e.trim().trim_matches('"').to_string())
                        .filter(|s| !s.is_empty());
                    let verified_ack = slot_ack.filter(|ack| {
                        let (Some(expected_lp), Some(e)) = (
                            probe_lock_pubs.get(&target.norm_write_url),
                            normalized_etag.as_deref(),
                        ) else {
                            return false;
                        };
                        ack.verify(expected_lp, &target.cap_pubkey, upload_channel, e)
                    });
                    let anomaly = inspection
                        .mirror_anomalies
                        .get(&target.norm_write_url)
                        .cloned();
                    if is_delta_upload {
                        if let Some(m) = backup_sync_state
                            .mirrors_by_write_url
                            .get_mut(&target.norm_write_url)
                        {
                            m.delta_active = true;
                            m.delta_slot_etag = normalized_etag;
                            m.last_synced_epoch = payloads.local_epoch;
                            m.last_synced_tx_nonce = payloads.local_tx_nonce;
                            m.last_synced_seal_hash = payloads.local_seal_hash.clone();
                            if let Some(ack) = verified_ack {
                                m.last_slot_ack = Some(ack);
                            }
                            m.last_known_ttl_days = target.ttl_days.map(u64::from);
                            if anomaly.is_some() {
                                m.anomaly = anomaly;
                            }
                        }
                    } else {
                        stats.base_uploaded_any = true;
                        let delta_cleared = companion_cleared || target.remote_delta_etag.is_none();
                        if let Some(ref new_sha) = payloads.base_manifest_sha256 {
                            backup_sync_state.mirrors_by_write_url.insert(
                                target.norm_write_url.clone(),
                                crate::state::BackupMirrorState {
                                    base_manifest_sha256: new_sha.clone(),
                                    base_slot_etag: normalized_etag,
                                    delta_slot_etag: if delta_cleared {
                                        None
                                    } else {
                                        target.remote_delta_etag.clone()
                                    },
                                    base_uploaded_at: upload_now_secs,
                                    base_padded_bytes: upload_bytes.len(),
                                    delta_active: !delta_cleared,
                                    last_synced_epoch: payloads.local_epoch,
                                    last_synced_tx_nonce: payloads.local_tx_nonce,
                                    last_synced_seal_hash: payloads.local_seal_hash.clone(),
                                    last_slot_ack: verified_ack,
                                    last_known_ttl_days: target.ttl_days.map(u64::from),
                                    anomaly,
                                },
                            );
                        }
                    }
                }
                Ok(crate::sync_client::PutSlotOutcome::PreconditionFailed { .. }) => {
                    stats.errors.push(format!(
                        "Upload skipped for {}: remote backup changed concurrently (HTTP 412)",
                        target.desc.write_url
                    ));
                }
                Err(e) => {
                    state.record_origin_cooldown_for_channel_error(
                        &target.desc.write_url,
                        upload_channel,
                        &e,
                    );
                    if let Some(secs) = e.retry_after_secs() {
                        stats.max_retry_after_secs = Some(
                            stats
                                .max_retry_after_secs
                                .map_or(secs, |prev| prev.max(secs)),
                        );
                    }
                    stats
                        .errors
                        .push(format!("Upload to {} failed: {}", target.desc.write_url, e));
                }
            }
        }
        Err(e) => {
            stats.errors.push(format!(
                "Signing failed for {}: {}",
                target.desc.write_url, e
            ));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn commit_post_upload_backup_state(
    state: &AppState,
    session: &crate::session::SessionToken,
    pw: Option<&str>,
    payloads: PreparedBackupPayloads,
    inspection: &MirrorInspectionOutcome,
    backup_sync_state: &mut crate::state::StoredBackupSyncState,
    stats: &BackupUploadStats,
) -> Result<Option<String>, FrontendError> {
    let mut state_dirty = stats.state_dirty;
    if !inspection.mirror_anomalies.is_empty() {
        for (url, anomaly) in &inspection.mirror_anomalies {
            if let Some(m) = backup_sync_state.mirrors_by_write_url.get_mut(url) {
                m.anomaly = Some(anomaly.clone());
                state_dirty = true;
            }
        }
    }

    if state_dirty {
        if stats.base_uploaded_any {
            if let (Some(new_bytes), Some(new_sha)) =
                (payloads.base_manifest_bytes, payloads.base_manifest_sha256)
            {
                backup_sync_state.base_manifest_bytes = Some(new_bytes);
                backup_sync_state.base_manifest_sha256 = Some(new_sha);
            }
        }
        state.with_session_required(
            session,
            "Active wallet session changed before backup sync state could be saved",
            |service| {
                crate::state::save_store(
                    service,
                    crate::state::STORE_BACKUP_SYNC_STATE,
                    backup_sync_state,
                    pw,
                )
                .map_err(FrontendError::from)
            },
        )?;
    }

    if let Some(alert) = inspection.pending_sync_alert.clone() {
        let _ = state.mutate_internal_lifecycle_for_session(session, pw, |lc| {
            let keep_higher = lc
                .wallet_sync_alert
                .as_ref()
                .is_some_and(|cur| cur.kind == "stale_local_backup" || cur.kind == "fork_detected");
            if !keep_higher {
                lc.wallet_sync_alert = Some(alert);
                return true;
            }
            false
        });
    }

    if stats.uploaded_to == 0 {
        return Ok(None);
    }

    let ts = Utc::now().to_rfc3339();
    let ts_clone = ts.clone();
    let all_mirrors_succeeded = stats.errors.is_empty();
    let _ = state.with_session(session, |service| {
        let current_seal_hash = service
            .get_current_seal()
            .ok()
            .flatten()
            .and_then(|seal| seal.compute_hash().ok());
        let seal_unchanged =
            payloads.pending_seal_hash.is_some() && current_seal_hash == payloads.pending_seal_hash;
        let clear_dirty = all_mirrors_succeeded && seal_unchanged;
        let mut lc = state
            .get_or_load_internal_lifecycle(service, pw)
            .map_err(FrontendError::from)?;
        lc.last_sync_backup_at = Some(ts_clone);
        if clear_dirty {
            lc.backup_dirty = false;
        }
        state
            .save_internal_lifecycle(service, lc, pw)
            .map_err(FrontendError::from)?;
        if clear_dirty {
            if let Some(ref seal_hash) = payloads.pending_seal_hash {
                if let Err(err) = service.acknowledge_seal_sync(seal_hash, pw) {
                    log::warn!("Post-sync seal acknowledgement deferred: {}", err);
                }
            }
        }
        Ok(())
    });
    Ok(Some(ts))
}

pub(crate) async fn sync_backup_with_standards_impl(
    password: Option<String>,
    is_wifi: Option<bool>,
    custom_standards: HashMap<String, String>,
    state: &AppState,
) -> Result<FrontendBackupSyncResult, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::DailyPay,
        password.as_deref(),
    )?;
    let _backup_guard = state.backup_op_lock.lock().await;
    let pw = resolved_pw.as_deref().map(String::as_str);

    let prep = match load_backup_sync_prep(state, &session, pw, is_wifi)? {
        BackupSyncPrep::Disabled => {
            return Ok(FrontendBackupSyncResult {
                uploaded_to: 0,
                authorized_targets: 0,
                padded_bytes: 0,
                timestamp: None,
                errors: Vec::new(),
                retry_after_secs: None,
                skipped_wifi_only: false,
            });
        }
        BackupSyncPrep::SkipWifi => {
            return Ok(FrontendBackupSyncResult {
                uploaded_to: 0,
                authorized_targets: 0,
                padded_bytes: 0,
                timestamp: None,
                errors: Vec::new(),
                retry_after_secs: None,
                skipped_wifi_only: true,
            });
        }
        BackupSyncPrep::Ready(boxed) => *boxed,
    };

    // Gather active non-revoked backup sync targets via canonical helper (own -> friend -> public).
    let own_desc_opt = prep
        .own_admin_opt
        .as_ref()
        .filter(|a| a.revocation.is_none())
        .map(|a| &a.descriptor);
    let candidate_targets = collect_backup_sync_targets(&prep.security_policy, own_desc_opt, None);

    if candidate_targets.is_empty() {
        return Ok(FrontendBackupSyncResult {
            uploaded_to: 0,
            authorized_targets: 0,
            padded_bytes: 0,
            timestamp: None,
            errors: Vec::new(),
            retry_after_secs: None,
            skipped_wifi_only: false,
        });
    }

    // Probe which candidate drops authorize channel "backup"
    let probe_client = crate::sync_client::create_sync_probe_client();
    let (authorized_targets, probe_errors, probe_retry_after) = discover_authorized_backup_targets(
        state,
        &probe_client,
        candidate_targets,
        &prep.master_seed,
        &prep.my_ed_sk,
    )
    .await;

    let authorized_count = authorized_targets.len();
    if authorized_targets.is_empty() {
        return Ok(FrontendBackupSyncResult {
            uploaded_to: 0,
            authorized_targets: 0,
            padded_bytes: 0,
            timestamp: None,
            errors: probe_errors,
            retry_after_secs: probe_retry_after,
            skipped_wifi_only: false,
        });
    }

    let preflight_now_secs = crate::sync_client::current_unix_timestamp();

    let mut preflight = load_preflight_backup_context(state, &session, pw)?;
    let mut inspection = inspect_remote_mirrors_for_anomalies(
        state,
        &session,
        pw,
        &probe_client,
        &authorized_targets,
        &prep.master_seed,
        &preflight.backup_sync_state,
        preflight.preflight_epoch,
        preflight.preflight_tx_nonce,
        preflight_now_secs,
    )
    .await?;
    if let Some(early) = inspection.early_abort.take() {
        return Ok(early);
    }

    let mut initial_errors = probe_errors;
    initial_errors.extend(std::mem::take(&mut inspection.errors));

    if authorized_targets
        .iter()
        .all(|t| inspection.skip_urls.contains(&t.norm_write_url))
    {
        return Ok(FrontendBackupSyncResult {
            uploaded_to: 0,
            authorized_targets: authorized_count,
            padded_bytes: 0,
            timestamp: None,
            errors: initial_errors,
            retry_after_secs: probe_retry_after,
            skipped_wifi_only: false,
        });
    }

    let max_base_bytes = authorized_targets
        .iter()
        .filter(|t| !inspection.skip_urls.contains(&t.norm_write_url))
        .map(|t| t.effective_base_max_bytes)
        .max()
        .unwrap_or(humoco_market::DROP_BACKUP_MAX_BYTES);
    let max_delta_bytes = authorized_targets
        .iter()
        .filter(|t| !inspection.skip_urls.contains(&t.norm_write_url) && t.delta_authorized)
        .map(|t| t.effective_delta_max_bytes)
        .max()
        .unwrap_or(humoco_market::DROP_BACKUP_DELTA_MAX_BYTES);

    let payloads = prepare_backup_payloads(
        state,
        &session,
        pw,
        &prep.master_seed,
        custom_standards,
        &authorized_targets,
        &preflight.backup_sync_state,
        &inspection,
        preflight_now_secs,
        max_base_bytes,
        max_delta_bytes,
    )?;

    let client = crate::sync_client::create_sync_http_client();
    let mut stats = BackupUploadStats {
        uploaded_to: 0,
        last_uploaded_bytes: 0,
        base_uploaded_any: false,
        state_dirty: false,
        max_retry_after_secs: probe_retry_after,
        errors: initial_errors,
    };

    for target in authorized_targets {
        upload_backup_to_target(
            state,
            &client,
            target,
            &prep,
            &payloads,
            &inspection,
            &preflight.probe_lock_pubs,
            &mut preflight.backup_sync_state,
            &mut stats,
        )
        .await;
    }

    let timestamp_str = commit_post_upload_backup_state(
        state,
        &session,
        pw,
        payloads,
        &inspection,
        &mut preflight.backup_sync_state,
        &stats,
    )?;

    Ok(FrontendBackupSyncResult {
        uploaded_to: stats.uploaded_to,
        authorized_targets: authorized_count,
        padded_bytes: stats.last_uploaded_bytes,
        timestamp: timestamp_str,
        errors: stats.errors,
        retry_after_secs: stats.max_retry_after_secs,
        skipped_wifi_only: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_can_use_delta_rolls_over_at_half_of_short_server_ttl() {
        let write_url = "https://starter.example.org/sync.php".to_string();
        let norm_write_url = normalize_sync_url(&write_url);
        let base_uploaded_at = 1_000_000u64;

        let mut backup_state = crate::state::StoredBackupSyncState {
            base_manifest_sha256: Some("aa".repeat(32)),
            ..Default::default()
        };
        backup_state.mirrors_by_write_url.insert(
            norm_write_url.clone(),
            crate::state::BackupMirrorState {
                base_manifest_sha256: "aa".repeat(32),
                base_slot_etag: Some("etag1".to_string()),
                delta_slot_etag: None,
                base_uploaded_at,
                base_padded_bytes: 100_000,
                delta_active: false,
                last_synced_epoch: 1,
                last_synced_tx_nonce: 1,
                last_synced_seal_hash: "bb".repeat(32),
                last_slot_ack: None,
                last_known_ttl_days: Some(10),
                anomaly: None,
            },
        );

        let target = AuthorizedBackupTarget {
            desc: humoco_market::DropDescriptor {
                write_url,
                read_url: "https://starter.example.org/d".to_string(),
                slot_id: Some("cc".repeat(32)),
                drop_pub: "dd".repeat(32),
            },
            norm_write_url,
            cap_pubkey: "cc".repeat(32),
            remote_base_etag: Some("etag1".to_string()),
            remote_delta_etag: None,
            ttl_days: Some(10), // half TTL = 5 days (< 7 day BACKUP_BASE_TTL_SECS)
            effective_base_max_bytes: 1_000_000,
            effective_delta_max_bytes: 524_288,
            delta_authorized: true,
        };
        let empty_force = std::collections::HashSet::new();

        // At 4 days elapsed (< 5d), delta is allowed.
        assert!(target_can_use_delta(
            &target,
            &backup_state,
            10_000,
            base_uploaded_at + 4 * 86_400,
            &empty_force,
        ));
        // At exact 5 days elapsed (>= ttl_days / 2), full base rollover is forced.
        assert!(!target_can_use_delta(
            &target,
            &backup_state,
            10_000,
            base_uploaded_at + 5 * 86_400,
            &empty_force,
        ));
    }

    #[test]
    fn target_can_use_delta_enforces_delta_authorized_and_channel_limit_boundary() {
        let write_url = "https://starter.example.org/sync.php".to_string();
        let norm_write_url = normalize_sync_url(&write_url);
        let base_uploaded_at = 1_000_000u64;

        let mut backup_state = crate::state::StoredBackupSyncState {
            base_manifest_sha256: Some("aa".repeat(32)),
            ..Default::default()
        };
        backup_state.mirrors_by_write_url.insert(
            norm_write_url.clone(),
            crate::state::BackupMirrorState {
                base_manifest_sha256: "aa".repeat(32),
                base_slot_etag: Some("etag1".to_string()),
                delta_slot_etag: None,
                base_uploaded_at,
                base_padded_bytes: 2_000_000,
                delta_active: false,
                last_synced_epoch: 1,
                last_synced_tx_nonce: 1,
                last_synced_seal_hash: "bb".repeat(32),
                last_slot_ack: None,
                last_known_ttl_days: Some(30),
                anomaly: None,
            },
        );

        let mut target = AuthorizedBackupTarget {
            desc: humoco_market::DropDescriptor {
                write_url,
                read_url: "https://starter.example.org/d".to_string(),
                slot_id: Some("cc".repeat(32)),
                drop_pub: "dd".repeat(32),
            },
            norm_write_url,
            cap_pubkey: "cc".repeat(32),
            remote_base_etag: Some("etag1".to_string()),
            remote_delta_etag: None,
            ttl_days: Some(30),
            effective_base_max_bytes: 2_000_000,
            effective_delta_max_bytes: 65_536,
            delta_authorized: true,
        };
        let empty_force = std::collections::HashSet::new();

        assert!(target_can_use_delta(
            &target,
            &backup_state,
            65_536,
            base_uploaded_at + 60,
            &empty_force,
        ));
        assert!(!target_can_use_delta(
            &target,
            &backup_state,
            65_537,
            base_uploaded_at + 60,
            &empty_force,
        ));

        target.delta_authorized = false;
        assert!(!target_can_use_delta(
            &target,
            &backup_state,
            65_536,
            base_uploaded_at + 60,
            &empty_force,
        ));
    }

    #[test]
    fn load_backup_sync_prep_rejects_locked_wallet_fail_closed() {
        struct CleanDir(std::path::PathBuf);
        impl Drop for CleanDir {
            fn drop(&mut self) {
                if let Err(err) = std::fs::remove_dir_all(&self.0) {
                    eprintln!("test temp cleanup skipped: {err}");
                }
            }
        }
        let dir = CleanDir(crate::test_support::temp_test_dir("sync_prep_lock"));
        let pw = "TestSyncLock123!";
        let svc = crate::test_support::setup_test_app(
            &dir.0,
            "LockSyncUser",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let policy = crate::settings::SecurityPolicy {
            sync_backup_enabled: true,
            ..Default::default()
        };
        let state = AppState::new(svc);
        let session = {
            let mut s = state.lock_service().unwrap();
            state.initialize_profile_session(&mut s, pw).unwrap();
            state
                .save_security_policy(&mut s, policy, Some(pw))
                .unwrap();
            s.persist_seal_lock_reason(
                human_money_core::models::seal::SealLockReason::ForkDetected,
                Some(pw),
            )
            .unwrap();
            state.session_token_for_service(&s).unwrap()
        };
        let res = load_backup_sync_prep(&state, &session, Some(pw), None);
        assert!(
            matches!(
                res,
                Err(ref err) if err.message.to_lowercase().contains("locked")
            ),
            "#13d: locked wallet must fail closed with locked-wallet error in load_backup_sync_prep before HTTP backup probe/upload, got err={:?}",
            res.err()
        );
    }
}
