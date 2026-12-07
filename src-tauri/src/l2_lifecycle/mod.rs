//! Sync-Lock committee lifecycle orchestration (`APP-071`, Concept §5.4–§5.7):
//! - Permanent `ServerOffenderList` persistence and equivocation recording (`WOT-013`).
//! - `KeySuccessorAttestation` storage and 4-stage long-term manifest discovery cascade (§5.6).
//! - Periodic server health checks with 5-day hysteresis (immediate on `SyncRevocationNotice` / `410`).
//! - Crash-resumable 3-phase committee rotation (`propose` -> `fetch_snapshot`/`import` -> `commit`/`finalize`).
//! - Automatic guarantor vetoing of unauthorized or protection-reducing proposals during timelock.
//! - Regular L1 `Tx_claim` at guarantors (§5.7).

use std::collections::{BTreeMap, BTreeSet};

use ed25519_dalek::SigningKey;
use human_money_core::humoco_proto::{
    ImportAck, MigrationProposal, QuorumCertificate, SnapshotExport,
};
use human_money_core::models::profile::UserIdentity;
use human_money_core::services::l2_rotation;
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::models::FrontendError;

mod discovery;
mod offenders;
mod rotation_policy;
mod rotation_runner;

#[cfg(test)]
mod tests;

pub(crate) use discovery::try_follow_relocation_notice;
pub use discovery::{
    discover_anchor_manifest, mirror_manifest_to_own_syncs, record_revoked_servers,
};
pub use offenders::{
    is_server_key_revoked, load_key_successor_attestations, load_server_offender_list,
    record_equivocation_and_refresh_cache, record_equivocation_proof, resolve_current_did,
    save_key_successor_attestations, save_server_offender_list,
};
pub(crate) use rotation_runner::maybe_run_background_lifecycle_tick;
#[cfg(test)]
pub(crate) use rotation_runner::run_lifecycle_tick_with_now;

pub const HEALTH_CHECK_INTERVAL_SECS: u64 = 6 * 3600;
pub const UNHEALTHY_HYSTERESIS_SECS: u64 = 5 * 86_400;

pub(crate) fn lifecycle_err(msg: impl Into<String>) -> FrontendError {
    FrontendError::from(msg.into())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredCosignerRole {
    pub anchor_id: String,
    pub cosigner_index: u8,
    pub context_nonce_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedCosignerVetoKey {
    pub context_nonce_hex: String,
    pub pub_hex: String,
    pub retired_at_secs: u64,
    #[serde(default)]
    pub expires_at_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum StoredRotationPhase {
    Proposed {
        proposal: MigrationProposal,
        effective_at_secs: u64,
    },
    Imported {
        proposal: MigrationProposal,
        imported_state_hash_hex: String,
        import_acks: Vec<ImportAck>,
        import_snapshots: Vec<SnapshotExport>,
        import_quorum_certificates: Vec<QuorumCertificate>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAnchorHealth {
    pub anchor_id: String,
    pub unhealthy_since_by_lock_pub: BTreeMap<String, u64>,
    pub revoked_lock_pubs: BTreeSet<String>,
    pub active_rotation: Option<StoredRotationPhase>,
    pub last_rotated_rev: u64,
    pub last_error: Option<String>,
}

impl StoredAnchorHealth {
    fn new(anchor_id: String) -> Self {
        Self {
            anchor_id,
            unhealthy_since_by_lock_pub: BTreeMap::new(),
            revoked_lock_pubs: BTreeSet::new(),
            active_rotation: None,
            last_rotated_rev: 1,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredL2LifecycleState {
    pub anchors: BTreeMap<String, StoredAnchorHealth>,
    #[serde(default)]
    pub cosigner_roles: BTreeMap<String, StoredCosignerRole>,
    #[serde(default)]
    pub active_cosigner_veto_key_nonce: Option<String>,
    #[serde(default)]
    pub active_cosigner_veto_pub_hex: Option<String>,
    #[serde(default)]
    pub archived_cosigner_veto_key_nonces: Vec<ArchivedCosignerVetoKey>,
    #[serde(default)]
    pub series_anchor_entries_used: BTreeMap<String, u32>,
    #[serde(default)]
    pub full_series_anchors: BTreeSet<String>,
    pub auto_vetoes_sent: u64,
    pub last_veto_reason: Option<String>,
}

/// Ensures an active random 32-byte cosigner veto key nonce exists in sealed lifecycle storage.
/// Returns `(nonce_bytes, newly_created)`.
pub fn ensure_active_cosigner_veto_key_nonce(
    lc_state: &mut StoredL2LifecycleState,
) -> Result<([u8; 32], bool), FrontendError> {
    if let Some(ref hex_nonce) = lc_state.active_cosigner_veto_key_nonce {
        if let Ok(bytes) = hex::decode(hex_nonce.trim()) {
            if let Ok(arr) = <[u8; 32]>::try_from(bytes.as_slice()) {
                return Ok((arr, false));
            }
        }
    }
    let mut nonce = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    lc_state.active_cosigner_veto_key_nonce = Some(hex::encode(nonce));
    Ok((nonce, true))
}

/// Derives the active pseudonymized cosigner veto keypair (creating its sealed nonce if absent).
/// Returns `(signing_key, pub_hex, newly_created)`.
pub fn ensure_active_cosigner_veto_keypair(
    lc_state: &mut StoredL2LifecycleState,
    identity: &UserIdentity,
) -> Result<(SigningKey, String, bool), FrontendError> {
    let (nonce, mut created) = ensure_active_cosigner_veto_key_nonce(lc_state)?;
    let sk = l2_rotation::derive_cosigner_mig_signing_key(identity, &nonce)
        .map_err(FrontendError::from)?;
    let pub_hex = hex::encode(sk.verifying_key().to_bytes());
    if lc_state.active_cosigner_veto_pub_hex.as_deref() != Some(pub_hex.as_str()) {
        lc_state.active_cosigner_veto_pub_hex = Some(pub_hex.clone());
        created = true;
    }
    Ok((sk, pub_hex, created))
}

/// Returns all active and archived non-expired cosigner veto public keys `[u8; 32]` from sealed state
/// without requiring full identity key unlock.
pub fn all_known_cosigner_veto_pubs(
    lc_state: &StoredL2LifecycleState,
    now_secs: u64,
) -> Vec<[u8; 32]> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push_hex = |h: &str| {
        if let Ok(pk) = human_money_core::humoco_proto::decode_hex_fixed::<32>(h.trim()) {
            if seen.insert(pk) {
                out.push(pk);
            }
        }
    };
    if let Some(ref active_pub) = lc_state.active_cosigner_veto_pub_hex {
        push_hex(active_pub);
    }
    for entry in &lc_state.archived_cosigner_veto_key_nonces {
        if entry.expires_at_secs.is_some_and(|exp| now_secs > exp) {
            continue;
        }
        push_hex(&entry.pub_hex);
    }
    out
}

/// Returns all active and archived non-expired cosigner veto `(SigningKey, pub_hex)` pairs.
pub fn all_cosigner_veto_keypairs(
    lc_state: &StoredL2LifecycleState,
    identity: &UserIdentity,
    now_secs: u64,
) -> Vec<(SigningKey, String)> {
    let mut out = Vec::new();
    let mut seen_pubs = BTreeSet::new();
    let mut push_nonce_hex = |nonce_hex: &str| {
        let Ok(bytes) = hex::decode(nonce_hex.trim()) else {
            return;
        };
        let Ok(sk) = l2_rotation::derive_cosigner_mig_signing_key(identity, &bytes) else {
            return;
        };
        let pub_hex = hex::encode(sk.verifying_key().to_bytes());
        if seen_pubs.insert(pub_hex.clone()) {
            out.push((sk, pub_hex));
        }
    };
    if let Some(ref active_hex) = lc_state.active_cosigner_veto_key_nonce {
        push_nonce_hex(active_hex);
    }
    for entry in &lc_state.archived_cosigner_veto_key_nonces {
        if entry.expires_at_secs.is_some_and(|exp| now_secs > exp) {
            continue;
        }
        push_nonce_hex(&entry.context_nonce_hex);
    }
    out
}

/// Rotates the active cosigner veto keypair, archiving the previous key until `expires_at_secs`
/// (e.g. max voucher lifetime) and pruning previously expired archived entries.
pub fn rotate_cosigner_veto_key(
    lc_state: &mut StoredL2LifecycleState,
    identity: &UserIdentity,
    now_secs: u64,
    archive_ttl_secs: u64,
) -> Result<String, FrontendError> {
    lc_state
        .archived_cosigner_veto_key_nonces
        .retain(|e| e.expires_at_secs.is_none_or(|exp| now_secs <= exp));
    if let Some(prev_nonce_hex) = lc_state.active_cosigner_veto_key_nonce.take() {
        if let Ok(prev_bytes) = hex::decode(prev_nonce_hex.trim()) {
            if let Ok(prev_sk) = l2_rotation::derive_cosigner_mig_signing_key(identity, &prev_bytes)
            {
                let pub_hex = hex::encode(prev_sk.verifying_key().to_bytes());
                lc_state
                    .archived_cosigner_veto_key_nonces
                    .push(ArchivedCosignerVetoKey {
                        context_nonce_hex: prev_nonce_hex,
                        pub_hex,
                        retired_at_secs: now_secs,
                        expires_at_secs: Some(now_secs.saturating_add(archive_ttl_secs)),
                    });
            }
        }
    }
    let (_sk, new_pub_hex, _) = ensure_active_cosigner_veto_keypair(lc_state, identity)?;
    Ok(new_pub_hex)
}

/// Increments recorded entry usage for an unvouched series anchor bucket.
pub fn record_series_anchor_usage(
    service: &mut human_money_core::app_service::AppService,
    anchor_hex: &str,
    delta: u32,
    password: Option<&str>,
) {
    if delta == 0 {
        return;
    }
    if let Ok(mut lc) = load_lifecycle_state(service, password) {
        let entry = lc
            .series_anchor_entries_used
            .entry(anchor_hex.to_string())
            .or_insert(0);
        *entry = entry.saturating_add(delta);
        let _ = save_lifecycle_state(service, &lc, password);
    }
}

/// Marks a series anchor as having hit HTTP `507 bucket_entry_limit_reached` so future issuances roll over cleanly.
pub fn mark_series_anchor_full(
    service: &mut human_money_core::app_service::AppService,
    anchor_hex: &str,
    password: Option<&str>,
) {
    if let Ok(mut lc) = load_lifecycle_state(service, password) {
        if lc.full_series_anchors.insert(anchor_hex.to_string()) {
            let _ = save_lifecycle_state(service, &lc, password);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendAnchorLifecycleDto {
    pub anchor_id: String,
    pub revision: u64,
    pub reduced_guarantor_protection: bool,
    pub unhealthy_servers: Vec<String>,
    pub revoked_servers: Vec<String>,
    pub active_rotation_phase: Option<String>,
    pub effective_at_secs: Option<u64>,
    pub last_checked_secs: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendL2LifecycleStatusDto {
    pub last_tick_secs: u64,
    pub tracked_anchors_count: usize,
    pub guarantor_roles_count: usize,
    pub server_offenders_count: usize,
    pub auto_vetoes_sent: u64,
    pub last_veto_reason: Option<String>,
    pub anchors: Vec<FrontendAnchorLifecycleDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendAnchorDiscoveryDto {
    pub anchor_id: String,
    pub revision: u64,
    pub threshold: u8,
    pub server_count: usize,
    pub reduced_guarantor_protection: bool,
    pub manifest_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendClaimBundleDto {
    pub bundle_data: Vec<u8>,
    pub bundle_id: String,
    pub guarantor_id: String,
    pub claimed_amount: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_deposit: Option<crate::models::FrontendPostDepositResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_deposit_error: Option<String>,
}

pub fn load_lifecycle_state(
    service: &mut human_money_core::app_service::AppService,
    password: Option<&str>,
) -> Result<StoredL2LifecycleState, FrontendError> {
    crate::state::load_store_or_default(service, crate::state::STORE_L2_LIFECYCLE, password)
        .map_err(FrontendError::from)
}

pub fn save_lifecycle_state(
    service: &mut human_money_core::app_service::AppService,
    lc_state: &StoredL2LifecycleState,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    crate::state::save_store(
        service,
        crate::state::STORE_L2_LIFECYCLE,
        lc_state,
        password,
    )
    .map_err(FrontendError::from)
}
