use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ed25519_dalek::Signer;
use rand::seq::SliceRandom;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tauri::Emitter;

use crate::models::{
    FrontendError, FrontendProbeSyncOrListResult, FrontendPublicSyncInfo,
    FrontendSyncConnectProgressEvent,
};
use crate::services::common::{canonical_drop_pub_hex, normalize_sync_url, SyncIdentityContext};
use crate::services::sync_engine::channel_reader::{
    probe_public_sync_impl, save_public_sync_with_metadata_for_generation_impl,
    PublicSyncSaveMetadata,
};
use crate::services::update_service;
use crate::state::AppState;
use crate::sync_client;

pub const POW_DIRECT_MAX_BITS: u8 = 24;
pub const POW_FALLBACK_MAX_BITS: u8 = 26;
pub const POW_HARD_REJECT_BITS: u8 = 27;
pub const POW_DIRECT_TIMEOUT_SECS: u64 = 90;
pub const POW_HIGH_LOAD_TIMEOUT_SECS: u64 = 90;
pub const STARTER_BACKUP_DEFAULT_TTL_DAYS: u32 = 90;
const POW_CANCEL_CHECK_INTERVAL: u64 = 10_000;
const MAX_LIST_TITLE_CHARS: usize = 120;

#[derive(Debug, Clone, Deserialize)]
struct SyncListJsonV1 {
    schema: String,
    #[serde(default)]
    title: Option<String>,
    servers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSyncList {
    pub title: Option<String>,
    pub servers: Vec<String>,
    pub verified_manifest: bool,
}

pub fn leading_zero_bits(digest: &[u8]) -> u8 {
    let mut zeros: u8 = 0;
    for byte in digest {
        if *byte == 0 {
            zeros = zeros.saturating_add(8);
        } else {
            zeros = zeros.saturating_add(byte.leading_zeros() as u8);
            break;
        }
    }
    zeros
}

pub fn format_pow_registration_message(
    drop_pub_hex: &str,
    pubkey_hex: &str,
    challenge: &str,
    nonce: &str,
) -> String {
    format!(
        "HUMOCO-SYNC-POW-REG-V1\n{}\n{}\n{}\n{}",
        drop_pub_hex.trim().to_ascii_lowercase(),
        pubkey_hex.trim().to_ascii_lowercase(),
        challenge.trim(),
        nonce.trim()
    )
}

pub fn parse_sync_list_json_bytes(bytes: &[u8]) -> Result<ParsedSyncList, FrontendError> {
    parse_sync_list_json_bytes_with_keys(
        bytes,
        crate::services::release_keys::ACTIVE_RELEASE_PUBKEY_HEX,
        crate::services::release_keys::BACKUP_RELEASE_PUBKEY_HEX,
    )
}

pub(crate) fn parse_sync_list_json_bytes_with_keys(
    bytes: &[u8],
    active_release_pubkey_hex: &str,
    backup_release_pubkey_hex: &str,
) -> Result<ParsedSyncList, FrontendError> {
    if bytes.len() > sync_client::MAX_SYNC_LIST_JSON_BYTES {
        return Err(FrontendError::with_code(
            "error.sync.listTooLarge",
            "Sync list JSON exceeds 64 KiB size limit",
        ));
    }

    if let Ok(payload) = update_service::parse_and_verify_manifest_envelope(
        bytes,
        active_release_pubkey_hex,
        backup_release_pubkey_hex,
    ) {
        let servers =
            update_service::validate_sync_list_urls_for_client(&payload.starter_sync_urls);
        if servers.is_empty() {
            return Err(FrontendError::with_code(
                "error.sync.emptyList",
                "Signed manifest does not contain any valid sync server URLs",
            ));
        }
        return Ok(ParsedSyncList {
            title: None,
            servers,
            verified_manifest: true,
        });
    }

    let list: SyncListJsonV1 = serde_json::from_slice(bytes).map_err(|e| {
        FrontendError::with_code(
            "error.sync.invalidListFormat",
            format!("Invalid sync list JSON format: {}", e),
        )
    })?;
    if list.schema.trim() != "humoco-sync-list-v1" {
        return Err(FrontendError::with_code(
            "error.sync.invalidListFormat",
            format!("Unsupported sync list schema '{}'", list.schema),
        ));
    }
    let servers = update_service::validate_sync_list_urls_for_client(&list.servers);
    if servers.is_empty() {
        return Err(FrontendError::with_code(
            "error.sync.emptyList",
            "Sync list contains no valid HTTPS sync server URLs",
        ));
    }
    let title = list.title.and_then(|raw| {
        let cleaned: String = raw
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(MAX_LIST_TITLE_CHARS)
            .collect();
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    });

    Ok(ParsedSyncList {
        title,
        servers,
        verified_manifest: false,
    })
}

pub fn solve_pow_challenge_blocking(
    challenge: &str,
    difficulty_bits: u8,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<String, FrontendError> {
    if difficulty_bits >= POW_HARD_REJECT_BITS {
        return Err(FrontendError::with_code(
            "error.sync.powDifficultyTooHigh",
            format!(
                "Server requested PoW difficulty {} bits (hard limit < {} bits)",
                difficulty_bits, POW_HARD_REJECT_BITS
            ),
        ));
    }
    let clean_challenge = challenge.trim();
    if clean_challenge.is_empty() {
        return Err(FrontendError::with_code(
            "error.sync.invalidPowChallenge",
            "Empty PoW challenge from server",
        ));
    }
    let started = Instant::now();
    for nonce in 0u64.. {
        if nonce % POW_CANCEL_CHECK_INTERVAL == 0 {
            if cancel.load(Ordering::Relaxed) {
                return Err(FrontendError::with_code(
                    "error.sync.cancelled",
                    "Sync connection cancelled",
                ));
            }
            if started.elapsed() >= timeout {
                return Err(FrontendError::with_code(
                    "error.sync.powTimeout",
                    "PoW computation timed out",
                ));
            }
        }
        let nonce_str = nonce.to_string();
        let mut hasher = Sha256::new();
        hasher.update(clean_challenge.as_bytes());
        hasher.update(b":");
        hasher.update(nonce_str.as_bytes());
        let digest = hasher.finalize();
        if leading_zero_bits(&digest) >= difficulty_bits {
            return Ok(nonce_str);
        }
    }
    unreachable!("u64 nonce loop exhausted")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PowDifficultyTier {
    Direct,
    HighLoadFallback,
    HardReject,
}

pub(crate) fn classify_pow_difficulty(bits: u8) -> PowDifficultyTier {
    if bits >= POW_HARD_REJECT_BITS {
        PowDifficultyTier::HardReject
    } else if bits > POW_DIRECT_MAX_BITS {
        PowDifficultyTier::HighLoadFallback
    } else {
        PowDifficultyTier::Direct
    }
}

fn emit_connect_progress(
    app: Option<&tauri::AppHandle>,
    phase: &str,
    server_url: Option<&str>,
    difficulty_bits: Option<u8>,
    attempt: usize,
    total: usize,
    high_load_fallback: bool,
) {
    let Some(app_handle) = app else {
        return;
    };
    let server_host = server_url.and_then(|u| {
        reqwest::Url::parse(u)
            .ok()
            .and_then(|p| p.host_str().map(|h| h.to_ascii_lowercase()))
    });
    let _ = app_handle.emit(
        "humoco://sync-connect-progress",
        FrontendSyncConnectProgressEvent {
            phase: phase.to_string(),
            server_host,
            difficulty_bits,
            attempt,
            total,
            high_load_fallback,
        },
    );
}

#[derive(Debug, Clone)]
struct HighLoadCandidate {
    canonical_url: String,
    read_url: String,
    drop_pub: String,
    register_url: String,
    difficulty_bits: u8,
}

enum PassOneOutcome {
    Connected(FrontendPublicSyncInfo),
    DeferredHighLoad(HighLoadCandidate),
    Failed(FrontendError),
}

pub async fn probe_sync_or_list_impl(
    url: String,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendProbeSyncOrListResult, FrontendError> {
    let trimmed = url.trim().to_string();
    if trimmed.is_empty() {
        return Err(FrontendError::from("Sync URL cannot be empty".to_string()));
    }
    if update_service::is_json_list_url(&trimmed) {
        let _ =
            state.authorize_session(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
        let candidate_url = if !trimmed.contains("://") {
            format!("https://{}", trimmed)
        } else {
            trimmed
        };
        sync_client::validate_sync_url(&candidate_url).map_err(FrontendError::from)?;
        let client = sync_client::create_sync_probe_client();
        let bytes = sync_client::fetch_bounded_json_list_bytes(&client, &candidate_url)
            .await
            .map_err(FrontendError::from)?;
        let parsed = parse_sync_list_json_bytes(&bytes)?;
        return Ok(FrontendProbeSyncOrListResult::List {
            list_url: candidate_url,
            title: parsed.title,
            server_count: parsed.servers.len(),
            servers: parsed.servers,
            verified_manifest: parsed.verified_manifest,
        });
    }

    let probe = probe_public_sync_impl(trimmed, password, state).await?;
    Ok(FrontendProbeSyncOrListResult::Server { probe })
}

pub fn cancel_sync_connect_impl(state: &AppState) -> Result<(), FrontendError> {
    state.cancel_active_sync_connect();
    Ok(())
}

pub async fn connect_starter_sync_impl(
    password: Option<String>,
    exclude_urls: Option<Vec<String>>,
    state: &AppState,
    app: tauri::AppHandle,
) -> Result<FrontendPublicSyncInfo, FrontendError> {
    // Authorization required BEFORE any network contact or PoW work.
    let auth = state.authorize_session(crate::state::RequiredAccess::Full, password.as_deref())?;
    let pw = auth.pw().map(str::to_string);
    let raw_urls = update_service::fetch_verified_starter_sync_urls(&app).await;
    let candidates = update_service::validate_sync_list_urls_for_client(&raw_urls);
    connect_sync_candidates_impl(
        candidates,
        exclude_urls.unwrap_or_default(),
        true,
        pw,
        state,
        Some(&app),
    )
    .await
}

pub async fn connect_sync_from_list_impl(
    list_url: String,
    password: Option<String>,
    is_starter_sync: Option<bool>,
    state: &AppState,
    app: tauri::AppHandle,
) -> Result<FrontendPublicSyncInfo, FrontendError> {
    let auth = state.authorize_session(crate::state::RequiredAccess::Full, password.as_deref())?;
    let pw = auth.pw().map(str::to_string);
    let trimmed = list_url.trim();
    if !update_service::is_json_list_url(trimmed) {
        return Err(FrontendError::from(
            "URL does not point to a .json sync list".to_string(),
        ));
    }
    let normalized_list_url = if !trimmed.contains("://") {
        format!("https://{}", trimmed)
    } else {
        trimmed.to_string()
    };
    sync_client::validate_sync_url(&normalized_list_url).map_err(FrontendError::from)?;
    let client = sync_client::create_sync_probe_client();
    let bytes = sync_client::fetch_bounded_json_list_bytes(&client, &normalized_list_url)
        .await
        .map_err(FrontendError::from)?;
    let parsed = parse_sync_list_json_bytes(&bytes)?;
    connect_sync_candidates_impl(
        parsed.servers,
        Vec::new(),
        is_starter_sync.unwrap_or(false),
        pw,
        state,
        Some(&app),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn complete_pow_registration_on_server(
    client: &reqwest::Client,
    canonical_url: &str,
    norm_read_url: &str,
    clean_drop_pub: &str,
    register_url: &str,
    master_seed: &[u8; 32],
    my_prefix: Option<&str>,
    password: Option<&str>,
    is_starter_sync: bool,
    max_allowed_bits: u8,
    high_load_fallback: bool,
    attempt: usize,
    total: usize,
    expected_generation: u64,
    cancel_flag: &Arc<AtomicBool>,
    state: &AppState,
    app: Option<&tauri::AppHandle>,
) -> Result<FrontendPublicSyncInfo, FrontendError> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(FrontendError::with_code(
            "error.sync.cancelled",
            "Sync connection cancelled",
        ));
    }
    if !state.is_generation_current(expected_generation) {
        return Err(FrontendError::from("Wallet session locked".to_string()));
    }
    let (drop_sk, _drop_vk, access_pubkey) =
        humoco_market::derive_public_drop_keypair(master_seed, canonical_url)
            .map_err(|e| FrontendError::from(e.to_string()))?;

    let metadata = PublicSyncSaveMetadata {
        is_starter_sync,
        registration_mode: Some("pow".to_string()),
        backup_ttl_days: is_starter_sync.then_some(STARTER_BACKUP_DEFAULT_TTL_DAYS),
    };

    let chal_res = sync_client::request_pow_challenge(client, register_url, &access_pubkey).await;
    let chal = match chal_res {
        Ok(c) => c,
        Err(sync_client::SyncClientError::HttpStatus { status: 409, .. }) => {
            // Key is already registered on this server; verify and reuse if authorized.
            if let Ok(cap) = sync_client::head_slot_capability(
                client,
                canonical_url,
                &access_pubkey,
                my_prefix,
                "post",
            )
            .await
            {
                if cap.authorized {
                    return save_public_sync_with_metadata_for_generation_impl(
                        canonical_url.to_string(),
                        norm_read_url.to_string(),
                        clean_drop_pub.to_string(),
                        Some(register_url.to_string()),
                        true,
                        Some(metadata),
                        Some(expected_generation),
                        password.map(str::to_string),
                        state,
                    )
                    .await;
                }
            }
            return Err(FrontendError::with_code(
                "error.sync.alreadyRegistered",
                "Server reported conflict on registration",
            ));
        }
        Err(e) => return Err(FrontendError::from(e)),
    };

    if chal.difficulty_bits >= POW_HARD_REJECT_BITS {
        return Err(FrontendError::with_code(
            "error.sync.powDifficultyTooHigh",
            format!(
                "Server requested PoW difficulty {} bits (hard limit < {} bits)",
                chal.difficulty_bits, POW_HARD_REJECT_BITS
            ),
        ));
    }
    if chal.difficulty_bits > max_allowed_bits {
        return Err(FrontendError::with_code(
            "error.sync.powHighLoadDeferred",
            format!(
                "Server PoW difficulty {} bits exceeds direct threshold {}",
                chal.difficulty_bits, max_allowed_bits
            ),
        ));
    }

    emit_connect_progress(
        app,
        "solving_pow",
        Some(canonical_url),
        Some(chal.difficulty_bits),
        attempt,
        total,
        high_load_fallback || chal.difficulty_bits > POW_DIRECT_MAX_BITS,
    );

    let timeout = if high_load_fallback || chal.difficulty_bits > POW_DIRECT_MAX_BITS {
        Duration::from_secs(POW_HIGH_LOAD_TIMEOUT_SECS)
    } else {
        Duration::from_secs(POW_DIRECT_TIMEOUT_SECS)
    };
    let cancel_worker = Arc::clone(cancel_flag);
    let chal_str = chal.challenge.clone();
    let diff = chal.difficulty_bits;

    let nonce = tokio::task::spawn_blocking(move || {
        solve_pow_challenge_blocking(&chal_str, diff, &cancel_worker, timeout)
    })
    .await
    .map_err(|e| FrontendError::from(format!("PoW task join failed: {}", e)))??;

    if cancel_flag.load(Ordering::Relaxed) {
        return Err(FrontendError::with_code(
            "error.sync.cancelled",
            "Sync connection cancelled",
        ));
    }
    if !state.is_generation_current(expected_generation) {
        return Err(FrontendError::from(
            "Active wallet changed before PoW registration could be submitted".to_string(),
        ));
    }

    emit_connect_progress(
        app,
        "registering",
        Some(canonical_url),
        Some(chal.difficulty_bits),
        attempt,
        total,
        high_load_fallback || chal.difficulty_bits > POW_DIRECT_MAX_BITS,
    );

    let msg =
        format_pow_registration_message(clean_drop_pub, &access_pubkey, &chal.challenge, &nonce);
    let sig_hex = hex::encode(drop_sk.sign(msg.as_bytes()).to_bytes());
    let submit_res = sync_client::submit_pow_registration(
        client,
        register_url,
        &access_pubkey,
        &chal.challenge,
        &nonce,
        &sig_hex,
    )
    .await
    .map_err(FrontendError::from)?;
    if !submit_res.registered {
        return Err(FrontendError::from(
            "Sync server rejected PoW registration".to_string(),
        ));
    }

    save_public_sync_with_metadata_for_generation_impl(
        canonical_url.to_string(),
        norm_read_url.to_string(),
        clean_drop_pub.to_string(),
        Some(register_url.to_string()),
        true,
        Some(metadata),
        Some(expected_generation),
        password.map(str::to_string),
        state,
    )
    .await
}

struct SyncConnectAttemptGuard<'a> {
    state: &'a AppState,
    token: Arc<AtomicBool>,
}

impl Drop for SyncConnectAttemptGuard<'_> {
    fn drop(&mut self) {
        self.state.finish_sync_connect_attempt(&self.token);
    }
}

pub(crate) async fn connect_sync_candidates_impl(
    raw_candidates: Vec<String>,
    exclude_urls: Vec<String>,
    is_starter_sync: bool,
    password: Option<String>,
    state: &AppState,
    app: Option<&tauri::AppHandle>,
) -> Result<FrontendPublicSyncInfo, FrontendError> {
    let auth = state.authorize_session(crate::state::RequiredAccess::Full, password.as_deref())?;
    let expected_generation = auth.generation();
    let pw = auth.pw().map(str::to_string);
    let cancel_flag = state.begin_sync_connect_attempt();
    let _attempt_guard = SyncConnectAttemptGuard {
        state,
        token: Arc::clone(&cancel_flag),
    };

    let (id_ctx, existing_excluded) = state.with_session_required(
        &auth.token,
        "Active wallet session changed before sync connection",
        |service| {
            let id_ctx = SyncIdentityContext::from_service(service, pw.as_deref())?;
            let policy = state
                .get_or_load_security_policy(service, pw.as_deref())
                .map_err(FrontendError::from)?;
            let mut excl: HashSet<String> = exclude_urls
                .iter()
                .map(|u| {
                    humoco_market::canonicalize_write_url(u)
                        .map(|c| normalize_sync_url(&c))
                        .unwrap_or_else(|_| normalize_sync_url(u))
                })
                .filter(|u| !u.is_empty())
                .collect();
            for ps in &policy.public_syncs {
                if ps.enabled
                    && !crate::services::sync_endpoints::is_endpoint_revoked(&ps.status)
                    && !ps.authorized_channels.is_empty()
                {
                    let nw = normalize_sync_url(&ps.write_url);
                    if !nw.is_empty() {
                        excl.insert(nw);
                    }
                }
            }
            Ok((id_ctx, excl))
        },
    )?;

    let mut candidates: Vec<String> = Vec::new();
    for raw in raw_candidates {
        let Ok(canon) = humoco_market::canonicalize_write_url(&raw) else {
            continue;
        };
        let norm = normalize_sync_url(&canon);
        if norm.is_empty()
            || existing_excluded.contains(&norm)
            || candidates.contains(&canon)
            || sync_client::validate_sync_url(&canon).is_err()
        {
            continue;
        }
        candidates.push(canon);
    }
    if candidates.is_empty() {
        return Err(FrontendError::with_code(
            "error.sync.noCandidates",
            "No new sync servers available to connect",
        ));
    }

    // Strict decentralized random selection (never compare or pick lowest PoW across servers).
    candidates.shuffle(&mut rand::rngs::OsRng);

    let client = sync_client::create_sync_probe_client();
    let total = candidates.len();
    let mut high_load_candidates: Vec<HighLoadCandidate> = Vec::new();
    let mut last_error: Option<FrontendError> = None;

    // Pass 1: probe candidates in shuffled order, connecting only to <= POW_DIRECT_MAX_BITS (24).
    for (idx, canonical_url) in candidates.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(FrontendError::with_code(
                "error.sync.cancelled",
                "Sync connection cancelled",
            ));
        }
        if !state.is_generation_current(expected_generation) {
            return Err(FrontendError::from("Wallet session locked".to_string()));
        }

        emit_connect_progress(
            app,
            "probing",
            Some(canonical_url),
            None,
            idx + 1,
            total,
            false,
        );

        let info = match sync_client::fetch_sync_info(&client, canonical_url).await {
            Ok(info) => info,
            Err(e) => {
                last_error = Some(FrontendError::from(e));
                continue;
            }
        };
        let norm_read_url = normalize_sync_url(&info.read_url);
        if sync_client::validate_sync_read_url(&norm_read_url).is_err() {
            continue;
        }
        let Ok(clean_drop_pub) = canonical_drop_pub_hex(&info.drop_pub) else {
            continue;
        };
        let Some(ref reg_url) = info.register_url else {
            continue;
        };
        let supports_pow = info
            .registration
            .as_ref()
            .is_some_and(|r| r.gates.iter().any(|g| g == "pow"));
        if !supports_pow {
            continue;
        }
        let info_bits = info
            .registration
            .as_ref()
            .and_then(|r| r.pow_difficulty_bits)
            .unwrap_or(21);

        match classify_pow_difficulty(info_bits) {
            PowDifficultyTier::HardReject => {
                last_error = Some(FrontendError::with_code(
                    "error.sync.powDifficultyTooHigh",
                    format!(
                        "Server PoW difficulty {} bits exceeds safe maximum",
                        info_bits
                    ),
                ));
                continue;
            }
            PowDifficultyTier::HighLoadFallback => {
                high_load_candidates.push(HighLoadCandidate {
                    canonical_url: canonical_url.clone(),
                    read_url: norm_read_url,
                    drop_pub: clean_drop_pub,
                    register_url: reg_url.clone(),
                    difficulty_bits: info_bits,
                });
                continue;
            }
            PowDifficultyTier::Direct => {}
        }

        let outcome = match complete_pow_registration_on_server(
            &client,
            canonical_url,
            &norm_read_url,
            &clean_drop_pub,
            reg_url,
            &id_ctx.master_seed,
            id_ctx.my_prefix.as_deref(),
            pw.as_deref(),
            is_starter_sync,
            POW_DIRECT_MAX_BITS,
            false,
            idx + 1,
            total,
            expected_generation,
            &cancel_flag,
            state,
            app,
        )
        .await
        {
            Ok(saved) => PassOneOutcome::Connected(saved),
            Err(e) if e.code == "error.sync.powHighLoadDeferred" => {
                PassOneOutcome::DeferredHighLoad(HighLoadCandidate {
                    canonical_url: canonical_url.clone(),
                    read_url: norm_read_url,
                    drop_pub: clean_drop_pub,
                    register_url: reg_url.clone(),
                    difficulty_bits: POW_DIRECT_MAX_BITS + 1,
                })
            }
            Err(e) if e.code == "error.sync.cancelled" => return Err(e),
            Err(e) => PassOneOutcome::Failed(e),
        };

        match outcome {
            PassOneOutcome::Connected(saved) => {
                state.wake_sync_coordinator(crate::state::SyncWakeRequest {
                    market: true,
                    post: true,
                    sync_backup: true,
                    ..Default::default()
                });
                return Ok(saved);
            }
            PassOneOutcome::DeferredHighLoad(cand) => {
                high_load_candidates.push(cand);
            }
            PassOneOutcome::Failed(e) => {
                last_error = Some(e);
            }
        }
    }

    // Pass 2: Emergency high-load fallback (25-26 bits) only if no lighter server worked.
    let fb_total = high_load_candidates.len();
    for (idx, cand) in high_load_candidates.into_iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(FrontendError::with_code(
                "error.sync.cancelled",
                "Sync connection cancelled",
            ));
        }
        if !state.is_generation_current(expected_generation) {
            return Err(FrontendError::from("Wallet session locked".to_string()));
        }
        emit_connect_progress(
            app,
            "high_load_fallback",
            Some(&cand.canonical_url),
            Some(cand.difficulty_bits),
            idx + 1,
            fb_total,
            true,
        );
        match complete_pow_registration_on_server(
            &client,
            &cand.canonical_url,
            &cand.read_url,
            &cand.drop_pub,
            &cand.register_url,
            &id_ctx.master_seed,
            id_ctx.my_prefix.as_deref(),
            pw.as_deref(),
            is_starter_sync,
            POW_FALLBACK_MAX_BITS,
            true,
            idx + 1,
            fb_total,
            expected_generation,
            &cancel_flag,
            state,
            app,
        )
        .await
        {
            Ok(saved) => {
                state.wake_sync_coordinator(crate::state::SyncWakeRequest {
                    market: true,
                    post: true,
                    sync_backup: true,
                    ..Default::default()
                });
                return Ok(saved);
            }
            Err(e) if e.code == "error.sync.cancelled" => return Err(e),
            Err(e) => {
                last_error = Some(e);
            }
        }
    }

    Err(last_error.unwrap_or_else(|| {
        FrontendError::with_code(
            "error.sync.noReachableServer",
            "Could not connect to any public sync server",
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    use std::path::PathBuf;
    use std::sync::Mutex as StdMutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct LocalTempDir(PathBuf);
    impl Drop for LocalTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn make_temp_dir(prefix: &str) -> LocalTempDir {
        let p = std::env::temp_dir().join(format!("{prefix}_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        LocalTempDir(p)
    }

    #[test]
    fn parse_sync_list_json_bytes_accepts_list_v1_and_rejects_invalid_or_recursive() {
        let valid_json = br#"{
            "schema": "humoco-sync-list-v1",
            "title": "Community Syncs",
            "servers": [
                "https://alpha.example.org",
                "https://nested.example.org/other.json",
                "http://insecure.example.org/sync.php",
                "https://192.168.1.5/sync.php",
                "https://beta.example.org/sub/sync.php"
            ]
        }"#;
        let parsed = parse_sync_list_json_bytes(valid_json).unwrap();
        assert!(!parsed.verified_manifest);
        assert_eq!(parsed.title.as_deref(), Some("Community Syncs"));
        assert_eq!(
            parsed.servers,
            vec![
                "https://alpha.example.org/sync.php".to_string(),
                "https://beta.example.org/sub/sync.php".to_string(),
            ]
        );

        let recursive_only =
            br#"{"schema":"humoco-sync-list-v1","servers":["https://evil.example/loop.json"]}"#;
        let err = parse_sync_list_json_bytes(recursive_only).unwrap_err();
        assert_eq!(err.code, "error.sync.emptyList");

        let wrong_schema = br#"{"schema":"other-v1","servers":["https://a.example.org"]}"#;
        let err_schema = parse_sync_list_json_bytes(wrong_schema).unwrap_err();
        assert_eq!(err_schema.code, "error.sync.invalidListFormat");

        let oversized = vec![b' '; sync_client::MAX_SYNC_LIST_JSON_BYTES + 1];
        let err_big = parse_sync_list_json_bytes(&oversized).unwrap_err();
        assert_eq!(err_big.code, "error.sync.listTooLarge");
    }

    #[test]
    fn classify_and_solve_pow_enforces_exact_tier_bounds_and_cancel() {
        assert_eq!(classify_pow_difficulty(24), PowDifficultyTier::Direct);
        assert_eq!(
            classify_pow_difficulty(25),
            PowDifficultyTier::HighLoadFallback
        );
        assert_eq!(
            classify_pow_difficulty(26),
            PowDifficultyTier::HighLoadFallback
        );
        assert_eq!(classify_pow_difficulty(27), PowDifficultyTier::HardReject);

        let never_cancel = AtomicBool::new(false);
        let too_high = solve_pow_challenge_blocking(
            "abc.27.9999999999.1.tag",
            POW_HARD_REJECT_BITS,
            &never_cancel,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(too_high.code, "error.sync.powDifficultyTooHigh");

        let pre_cancelled = AtomicBool::new(true);
        let cancel_err = solve_pow_challenge_blocking(
            "abc.8.9999999999.1.tag",
            8,
            &pre_cancelled,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(cancel_err.code, "error.sync.cancelled");

        let challenge = "pk.6.9999999999.rnd.tag";
        let nonce =
            solve_pow_challenge_blocking(challenge, 6, &never_cancel, Duration::from_secs(5))
                .unwrap();
        let mut hasher = Sha256::new();
        hasher.update(challenge.as_bytes());
        hasher.update(b":");
        hasher.update(nonce.as_bytes());
        let digest = hasher.finalize();
        assert!(leading_zero_bits(&digest) >= 6);
    }

    async fn read_http_request(
        stream: &mut tokio::net::TcpStream,
    ) -> (String, String, Vec<(String, String)>, Vec<u8>) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut header_end = None;
        while header_end.is_none() {
            let n = stream.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
            }
        }
        let h_end = header_end.unwrap_or(buf.len());
        let header_str = String::from_utf8_lossy(&buf[..h_end]).to_string();
        let mut lines = header_str.lines();
        let req_line = lines.next().unwrap_or("");
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut headers = Vec::new();
        let mut content_len = 0usize;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                let vt = v.trim().to_string();
                if kl == "content-length" {
                    content_len = vt.parse::<usize>().unwrap_or(0);
                }
                headers.push((kl, vt));
            }
        }
        while buf.len() < h_end + content_len {
            let n = stream.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let body = buf[h_end..buf.len().min(h_end + content_len)].to_vec();
        (method, path, headers, body)
    }

    async fn spawn_mock_pow_sync_server(
        difficulty_bits: u8,
    ) -> (
        String,
        Arc<StdMutex<Vec<String>>>,
        Arc<StdMutex<usize>>,
        tokio::task::JoinHandle<()>,
    ) {
        let sk = ed25519_dalek::SigningKey::from_bytes(&[difficulty_bits.wrapping_add(11); 32]);
        let drop_pub_hex = hex::encode(sk.verifying_key().to_bytes());
        let reg_keys = Arc::new(StdMutex::new(Vec::<String>::new()));
        let chal_reqs = Arc::new(StdMutex::new(0usize));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base_url = format!("http://127.0.0.1:{port}");
        let base_ret = base_url.clone();
        let reg_keys_srv = Arc::clone(&reg_keys);
        let chal_reqs_srv = Arc::clone(&chal_reqs);

        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let base_url = base_url.clone();
                let drop_pub_hex = drop_pub_hex.clone();
                let reg_keys = Arc::clone(&reg_keys_srv);
                let chal_reqs = Arc::clone(&chal_reqs_srv);
                tokio::spawn(async move {
                    let (method, path, headers, body) = read_http_request(&mut stream).await;
                    let resp_bytes = match (method.as_str(), path.as_str()) {
                        ("GET", "/sync.php?info") => {
                            let payload = serde_json::json!({
                                "protocol_version": 1,
                                "drop_pub": drop_pub_hex,
                                "read_url": format!("{base_url}/d"),
                                "register_url": format!("{base_url}/register"),
                                "channels": ["post", "card", "wot", "backup"],
                                "registration": {
                                    "gates": ["pow"],
                                    "pow_difficulty_bits": difficulty_bits,
                                }
                            })
                            .to_string();
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            )
                            .into_bytes()
                        }
                        ("HEAD", "/sync.php") => {
                            let pk = headers
                                .iter()
                                .find(|(k, _)| k == "x-drop-pubkey")
                                .map(|(_, v)| v.as_str())
                                .unwrap_or("");
                            let authorized = reg_keys.lock().unwrap().iter().any(|k| k == pk);
                            let val = if authorized { "true" } else { "false" };
                            format!(
                                "HTTP/1.1 200 OK\r\nX-Drop-Authorized: {val}\r\nContent-Length: 0\r\n\r\n"
                            )
                            .into_bytes()
                        }
                        ("POST", "/register/pow/challenge") => {
                            *chal_reqs.lock().unwrap() += 1;
                            let json_body: serde_json::Value =
                                serde_json::from_slice(&body).unwrap_or_default();
                            let pk = json_body["pubkey"].as_str().unwrap_or("");
                            let payload = serde_json::json!({
                                "challenge": format!("{pk}.{difficulty_bits}.9999999999.1.sig"),
                                "difficulty_bits": difficulty_bits,
                                "expires_at": 9999999999u64,
                            })
                            .to_string();
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            )
                            .into_bytes()
                        }
                        ("POST", "/register/pow/submit") => {
                            let json_body: serde_json::Value =
                                serde_json::from_slice(&body).unwrap_or_default();
                            let pk = json_body["pubkey"].as_str().unwrap_or("").to_string();
                            let chal = json_body["challenge"].as_str().unwrap_or("");
                            let nonce = json_body["nonce"].as_str().unwrap_or("");
                            let sig_hex = json_body["signature"].as_str().unwrap_or("");
                            let msg = format!(
                                "HUMOCO-SYNC-POW-REG-V1\n{}\n{}\n{}\n{}",
                                drop_pub_hex.trim().to_ascii_lowercase(),
                                pk.trim().to_ascii_lowercase(),
                                chal.trim(),
                                nonce.trim()
                            );
                            let pk_bytes: [u8; 32] = hex::decode(&pk).unwrap().try_into().unwrap();
                            let sig_bytes: [u8; 64] =
                                hex::decode(sig_hex).unwrap().try_into().unwrap();
                            let vk = VerifyingKey::from_bytes(&pk_bytes).unwrap();
                            let sig = Signature::from_bytes(&sig_bytes);
                            vk.verify(msg.as_bytes(), &sig).unwrap();
                            let mut h = Sha256::new();
                            h.update(chal.as_bytes());
                            h.update(b":");
                            h.update(nonce.as_bytes());
                            assert!(leading_zero_bits(&h.finalize()) >= difficulty_bits);
                            reg_keys.lock().unwrap().push(pk);
                            let payload = serde_json::json!({
                                "registered": true,
                                "profile": "free",
                                "channels": ["post", "card", "wot", "backup"]
                            })
                            .to_string();
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            )
                            .into_bytes()
                        }
                        _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
                    };
                    let _ = stream.write_all(&resp_bytes).await;
                });
            }
        });
        (base_ret, reg_keys, chal_reqs, handle)
    }

    #[tokio::test]
    async fn connect_sync_candidates_rejects_27bit_defers_25bit_and_persists_pow_registration() {
        let dir = make_temp_dir("starter_pow_e2e");
        let pw = "MasterPw123!";
        let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
            &dir.0,
            &human_money_core::test_utils::ACTORS.alice,
            "Alice",
            pw,
        );
        svc.unlock_session(pw, 600).unwrap();
        let state = crate::test_support::create_test_state(svc);

        // 1. 27-bit server must be hard-rejected even as sole candidate.
        let (b27, _rk27, ch27, h27) = spawn_mock_pow_sync_server(27).await;
        let err27 = connect_sync_candidates_impl(
            vec![format!("{b27}/sync.php")],
            Vec::new(),
            true,
            Some(pw.to_string()),
            &state,
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(err27.code, "error.sync.powDifficultyTooHigh");
        assert_eq!(*ch27.lock().unwrap(), 0);
        h27.abort();

        // 2. Between a 25-bit high-load server and a 4-bit server, Pass 1 must connect to 4-bit
        // without calling /pow/challenge on the 25-bit server regardless of shuffle order.
        let (b25, _rk25, ch25, h25) = spawn_mock_pow_sync_server(25).await;
        let (b4, rk4, _ch4, h4) = spawn_mock_pow_sync_server(4).await;
        let saved = connect_sync_candidates_impl(
            vec![format!("{b25}/sync.php"), format!("{b4}/sync.php")],
            Vec::new(),
            true,
            Some(pw.to_string()),
            &state,
            None,
        )
        .await
        .unwrap();
        h25.abort();
        h4.abort();

        assert_eq!(saved.write_url, format!("{b4}/sync.php"));
        assert!(saved.is_starter_sync);
        assert_eq!(saved.registration_mode.as_deref(), Some("pow"));
        assert_eq!(saved.backup_ttl_days, Some(90));
        assert_eq!(
            *ch25.lock().unwrap(),
            0,
            "25-bit server must be deferred behind lighter server"
        );
        assert_eq!(rk4.lock().unwrap().len(), 1);
    }

    #[test]
    fn parse_sync_list_json_bytes_verifies_signed_release_manifest_envelope() {
        use base64::Engine;
        let sk = ed25519_dalek::SigningKey::from_bytes(&[0x42; 32]);
        let pk_hex = hex::encode(sk.verifying_key().to_bytes());
        let backup_hex = hex::encode(
            ed25519_dalek::SigningKey::from_bytes(&[0x43; 32])
                .verifying_key()
                .to_bytes(),
        );
        let payload_json = serde_json::json!({
            "schema_version": 1,
            "manifest_seq": 5,
            "published_at": "2026-12-04T00:00:00Z",
            "app": {
                "version": "0.6.5",
                "release_url": "https://github.com/minutogit/human-money-app/releases/tag/v0.6.5"
            },
            "sync": {
                "latest_version": "0.1.6",
                "min_protocol_version": 1,
                "php_zip_url": "https://example.org/sync.zip",
                "php_zip_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
                "release_url": "https://example.org/sync"
            },
            "starter_sync_urls": ["https://s1.example.org", "http://bad.example.org/sync.php"]
        });
        let payload_bytes = serde_json::to_vec(&payload_json).unwrap();
        let payload_b64 = base64::engine::general_purpose::STANDARD.encode(&payload_bytes);
        let mut signed_msg = b"HUMOCO-RELEASE-MANIFEST-V1\n".to_vec();
        signed_msg.extend_from_slice(&payload_bytes);
        let sig_hex = hex::encode(sk.sign(&signed_msg).to_bytes());
        let envelope_bytes = serde_json::to_vec(&serde_json::json!({
            "payload_b64": payload_b64,
            "key_id": crate::services::release_keys::ACTIVE_RELEASE_KEY_ID,
            "sig": sig_hex,
        }))
        .unwrap();

        let parsed =
            parse_sync_list_json_bytes_with_keys(&envelope_bytes, &pk_hex, &backup_hex).unwrap();
        assert!(parsed.verified_manifest);
        assert_eq!(
            parsed.servers,
            vec!["https://s1.example.org/sync.php".to_string()]
        );

        // Tampered key MUST NOT verify as a signed manifest and falls back to invalidListFormat.
        let wrong_pk_hex = hex::encode([0x11; 32]);
        let err = parse_sync_list_json_bytes_with_keys(&envelope_bytes, &wrong_pk_hex, &backup_hex)
            .unwrap_err();
        assert_eq!(err.code, "error.sync.invalidListFormat");
    }

    #[test]
    fn leading_zero_bits_and_sync_list_size_boundaries() {
        assert_eq!(leading_zero_bits(&[]), 0);
        assert_eq!(leading_zero_bits(&[0xff]), 0);
        assert_eq!(leading_zero_bits(&[0x7f]), 1);
        assert_eq!(leading_zero_bits(&[0x00, 0x0f]), 12);
        assert_eq!(leading_zero_bits(&[0x00, 0x00, 0x01, 0xff]), 23);

        let prefix =
            r#"{"schema":"humoco-sync-list-v1","servers":["https://s1.example.org"],"title":""#;
        let suffix = r#""}"#;
        let exact_pad = sync_client::MAX_SYNC_LIST_JSON_BYTES - prefix.len() - suffix.len();
        let exact_bytes = format!("{prefix}{}{suffix}", "a".repeat(exact_pad));
        assert_eq!(exact_bytes.len(), sync_client::MAX_SYNC_LIST_JSON_BYTES);
        let parsed = parse_sync_list_json_bytes(exact_bytes.as_bytes()).unwrap();
        assert_eq!(
            parsed.servers,
            vec!["https://s1.example.org/sync.php".to_string()]
        );

        let over_bytes = format!("{exact_bytes} ");
        assert_eq!(over_bytes.len(), sync_client::MAX_SYNC_LIST_JSON_BYTES + 1);
        let err = parse_sync_list_json_bytes(over_bytes.as_bytes()).unwrap_err();
        assert_eq!(err.code, "error.sync.listTooLarge");
    }

    #[tokio::test]
    async fn connect_sync_candidates_runs_high_load_fallback_and_aborts_on_generation_change() {
        let dir = make_temp_dir("starter_pow_fallback_gen");
        let pw = "MasterPw123!";
        let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
            &dir.0,
            &human_money_core::test_utils::ACTORS.alice,
            "Alice",
            pw,
        );
        svc.unlock_session(pw, 600).unwrap();
        let state = crate::test_support::create_test_state(svc);

        // 1. Dynamic escalation: info says 25 bits (deferred in Pass 1) -> Pass 2 high-load fallback runs.
        // We reuse challenge_bits = 4 inside a custom mock that advertises 25 in ?info so solving stays fast!
        let sk = ed25519_dalek::SigningKey::from_bytes(&[0x77; 32]);
        let drop_pub_hex = hex::encode(sk.verifying_key().to_bytes());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base_url = format!("http://127.0.0.1:{port}");
        let srv_url = base_url.clone();
        let dp_srv = drop_pub_hex.clone();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let srv_url = srv_url.clone();
                let dp = dp_srv.clone();
                tokio::spawn(async move {
                    let (method, path, _headers, body) = read_http_request(&mut stream).await;
                    let resp_bytes = match (method.as_str(), path.as_str()) {
                        ("GET", "/sync.php?info") => {
                            let p = serde_json::json!({
                                "protocol_version": 1,
                                "drop_pub": dp,
                                "read_url": format!("{srv_url}/d"),
                                "register_url": format!("{srv_url}/register"),
                                "channels": ["post", "card", "wot", "backup"],
                                "registration": { "gates": ["pow"], "pow_difficulty_bits": 25 }
                            })
                            .to_string();
                            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", p.len(), p).into_bytes()
                        }
                        ("HEAD", "/sync.php") => b"HTTP/1.1 200 OK\r\nX-Drop-Authorized: true\r\nX-Drop-Authorized-Channels: post,card,wot,backup\r\nContent-Length: 0\r\n\r\n".to_vec(),
                        ("POST", "/register/pow/challenge") => {
                            let j: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
                            let pk = j["pubkey"].as_str().unwrap_or("");
                            let p = serde_json::json!({
                                "challenge": format!("{pk}.4.9999999999.1.sig"),
                                "difficulty_bits": 4,
                                "expires_at": 9999999999u64,
                            }).to_string();
                            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", p.len(), p).into_bytes()
                        }
                        ("POST", "/register/pow/submit") => {
                            let p = serde_json::json!({ "registered": true, "profile": "free", "channels": ["post", "card", "wot", "backup"] }).to_string();
                            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", p.len(), p).into_bytes()
                        }
                        _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
                    };
                    stream.write_all(&resp_bytes).await.unwrap();
                });
            }
        });

        let saved = connect_sync_candidates_impl(
            vec![format!("{base_url}/sync.php")],
            Vec::new(),
            true,
            Some(pw.to_string()),
            &state,
            None,
        )
        .await
        .unwrap();
        handle.abort();
        assert_eq!(saved.write_url, format!("{base_url}/sync.php"));

        let dir2 = make_temp_dir("starter_pow_gen_bump");
        let (mut svc2, _) = human_money_core::test_utils::setup_service_with_profile(
            &dir2.0,
            &human_money_core::test_utils::ACTORS.bob,
            "Bob",
            pw,
        );
        svc2.unlock_session(pw, 600).unwrap();
        let state2 = crate::test_support::create_test_state(svc2);
        let cancel_tok = state2.begin_sync_connect_attempt();
        // Bump generation while simulating mid-PoW session switch before save_public_sync_with_metadata_for_generation_impl
        let stale_gen = state2.current_session_generation();
        state2.session_generation.fetch_add(1, Ordering::SeqCst);
        let err = complete_pow_registration_on_server(
            &sync_client::create_sync_probe_client(),
            "https://unused.example.org/sync.php",
            "https://unused.example.org/d",
            &"aa".repeat(32),
            "https://unused.example.org/register",
            &[0x11; 32],
            None,
            Some(pw),
            true,
            POW_DIRECT_MAX_BITS,
            false,
            1,
            1,
            stale_gen,
            &cancel_tok,
            &state2,
            None,
        )
        .await
        .unwrap_err();
        state2.finish_sync_connect_attempt(&cancel_tok);
        assert!(
            err.message.contains("locked"),
            "Expected session lock/change error, got: {err:?}"
        );
        let policy = state2
            .get_or_load_security_policy(&mut state2.lock_service().unwrap(), Some(pw))
            .unwrap();
        assert!(
            policy.public_syncs.is_empty(),
            "No public sync may be written after session switch"
        );
    }
}
