use human_money_core::app_service::AppService;
use human_money_core::models::profile::UserIdentity;
use human_money_core::models::secure_container::{EncryptionType, PayloadType, SecureContainer};
use humoco_market::{
    canonicalize_owner_account_id, verify_guardian_vault_entry, GuardianVaultAck,
    GuardianVaultEntry, PAYLOAD_GUARDIAN_ACK_V1, PAYLOAD_GUARDIAN_ASSIGN_V1,
};

use super::session::resolve_ward_display_name;
use super::storage::{
    enqueue_recovery_container_to_outbox, load_guardian_vault, load_recovery_owner_state,
    save_guardian_vault_with_cache, save_recovery_owner_state_with_cache, seal_recovery_container,
};
use crate::models::{
    ExportedRecoveryPackageDto, FrontendError, GuardianAssignmentStatus, ImportedRecoveryPackageDto,
};
use crate::services::common::{are_dids_equal, SyncIdentityContext};
use crate::services::post_service::{
    collect_own_reply_syncs_with_own, load_post_state_with_service, merge_and_save_post_state,
};
use crate::state::AppState;

/// Structured outcome of validating & persisting an incoming `GuardianVaultEntry`.
pub(crate) enum AssignApplyError {
    /// Permanent validation/security rejection — drop message (no retry).
    Permanent(String),
    /// Transient storage/session failure — retry later or surface to caller.
    Transient(String),
}

impl AssignApplyError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Permanent(m) | Self::Transient(m) => m,
        }
    }

    pub(crate) fn is_transient(&self) -> bool {
        matches!(self, Self::Transient(_))
    }
}

/// Validates sender trust (`trust_level >= 1`), non-offender status, DID match, and cryptographic
/// `GuardianVaultEntry` signature, then upserts the ward into `GuardianVaultStore`.
pub(crate) fn verify_and_store_guardian_assign(
    state: &AppState,
    service: &mut AppService,
    sender_did: &str,
    decrypted_bytes: &[u8],
    password: Option<&str>,
) -> Result<GuardianVaultEntry, AssignApplyError> {
    let entry = serde_json::from_slice::<GuardianVaultEntry>(decrypted_bytes).map_err(|e| {
        AssignApplyError::Permanent(format!("Failed to parse GuardianVaultEntry: {}", e))
    })?;

    if !are_dids_equal(sender_did, &entry.owner_did) {
        return Err(AssignApplyError::Permanent(format!(
            "Guardian assign sender DID mismatch: {} != {}",
            sender_did, entry.owner_did
        )));
    }

    let is_offender = service
        .with_wallet(|w| {
            matches!(
                w.check_reputation(sender_did),
                human_money_core::models::conflict::TrustStatus::KnownOffender(_)
            )
        })
        .map_err(|e| AssignApplyError::Transient(format!("Wallet unavailable: {}", e)))?;

    if is_offender {
        return Err(AssignApplyError::Permanent(format!(
            "Guardian assign from known offender: {}",
            sender_did
        )));
    }

    let contacts = state
        .load_contacts(service, password)
        .map_err(|e| AssignApplyError::Transient(format!("Failed to load contacts: {}", e)))?;
    let is_trusted_contact = contacts
        .iter()
        .any(|c| are_dids_equal(&c.did, sender_did) && c.trust_level.unwrap_or(0) >= 1);
    if !is_trusted_contact {
        return Err(AssignApplyError::Permanent(format!(
            "Guardian assign from untrusted sender (trust < 1): {}",
            sender_did
        )));
    }

    verify_guardian_vault_entry(&entry)
        .map_err(|e| AssignApplyError::Permanent(format!("Invalid guardian vault entry: {}", e)))?;

    let mut vault = load_guardian_vault(service, password).map_err(|e| {
        AssignApplyError::Transient(format!("Failed to load guardian vault: {}", e.message))
    })?;
    vault.upsert_ward(entry.clone()).map_err(|e| {
        AssignApplyError::Permanent(format!("Failed to upsert guardian ward: {}", e))
    })?;
    save_guardian_vault_with_cache(state, service, &vault, password).map_err(|e| {
        AssignApplyError::Transient(format!("Failed to save guardian vault: {}", e.message))
    })?;

    Ok(entry)
}

/// Validates and applies a `GuardianVaultAck` to `STORE_RECOVERY_OWNER` when matching account & epoch.
/// Returns `Ok(Some((guardian_user_id, confirmed_count)))` when a matching guardian record was updated.
pub(crate) fn verify_and_apply_guardian_ack(
    state: &AppState,
    service: &mut AppService,
    my_user_id: &str,
    sender_did: &str,
    decrypted_bytes: &[u8],
    clamped_acked_at: u64,
    password: Option<&str>,
) -> Result<Option<(String, usize)>, FrontendError> {
    let ack = serde_json::from_slice::<GuardianVaultAck>(decrypted_bytes)
        .map_err(|e| FrontendError::from(format!("Failed to parse GuardianVaultAck: {}", e)))?;

    let Some(mut owner_state) = load_recovery_owner_state(service, password)? else {
        return Ok(None);
    };

    let same_account = matches!(
        (
            canonicalize_owner_account_id(&ack.owner_did),
            canonicalize_owner_account_id(my_user_id),
        ),
        (Ok(a), Ok(b)) if a == b
    );
    if !same_account || ack.rotation_epoch != owner_state.rotation_epoch {
        return Ok(None);
    }

    let mut matched_did: Option<String> = None;
    for g in &mut owner_state.guardians {
        if are_dids_equal(&g.user_id, sender_did) {
            g.status = GuardianAssignmentStatus::Confirmed {
                acked_at: clamped_acked_at,
            };
            matched_did = Some(g.user_id.clone());
        }
    }

    let confirmed_count = owner_state
        .guardians
        .iter()
        .filter(|g| matches!(g.status, GuardianAssignmentStatus::Confirmed { .. }))
        .count();

    if let Some(guardian_did) = matched_did {
        save_recovery_owner_state_with_cache(state, service, &owner_state, password)?;
        return Ok(Some((guardian_did, confirmed_count)));
    }

    Ok(None)
}

fn sanitize_filename_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.chars().take(32).collect()
    }
}

fn open_offline_authenticated_container(
    container_bytes: &[u8],
    my_identity: &UserIdentity,
) -> Result<(SecureContainer, PayloadType, Vec<u8>), FrontendError> {
    let container = SecureContainer::from_json_bytes(container_bytes)
        .map_err(|e| FrontendError::from(format!("Invalid .hmcrec recovery container: {}", e)))?;

    if container.et != EncryptionType::Asymmetric {
        return Err(FrontendError::from(
            "Recovery package must use asymmetric encryption".to_string(),
        ));
    }
    container
        .verify_integrity()
        .map_err(|e| FrontendError::from(format!("Recovery package integrity failed: {}", e)))?;

    if container.signature.is_empty() {
        return Err(FrontendError::from(
            "Recovery package is missing sender signature".to_string(),
        ));
    }

    let plaintext = match container.open(Some(my_identity), None) {
        Ok(b) => b,
        Err(orig_err) => {
            if my_identity.user_id.contains('@') {
                if let Ok(can) = crate::state::canonicalize_did(&my_identity.user_id) {
                    let mut alt = my_identity.clone();
                    alt.user_id = can;
                    container
                        .open(Some(&alt), None)
                        .map_err(FrontendError::from)?
                } else {
                    return Err(FrontendError::from(orig_err));
                }
            } else {
                return Err(FrontendError::from(orig_err));
            }
        }
    };

    let payload_type = container.c.clone();
    Ok((container, payload_type, plaintext))
}

/// Seals the persisted `GuardianVaultEntry` for `guardian_did` into an offline `.hmcrec`
/// (`PAYLOAD_GUARDIAN_ASSIGN_V1`) container addressed to that guardian.
pub fn export_guardian_share_package_impl(
    guardian_did: String,
    password: Option<&str>,
    state: &AppState,
) -> Result<ExportedRecoveryPackageDto, FrontendError> {
    let mut service = state.authorize_and_lock(crate::state::RequiredAccess::Full, password)?;
    let my_identity = service
        .with_wallet_and_identity(|_, id| id.clone())
        .map_err(FrontendError::from)?;
    let owner_state = load_recovery_owner_state(&mut service, password)?.ok_or_else(|| {
        FrontendError::from("Social recovery is not configured for this profile.".to_string())
    })?;

    let record = owner_state
        .guardians
        .iter()
        .find(|g| are_dids_equal(&g.user_id, &guardian_did))
        .ok_or_else(|| {
            FrontendError::from(
                "Selected guardian was not found in recovery configuration.".to_string(),
            )
        })?;

    let entry_bytes =
        serde_json::to_vec(&record.sealed_entry).map_err(|e| FrontendError::from(e.to_string()))?;
    let package_bytes = seal_recovery_container(
        &my_identity,
        &record.user_id,
        PAYLOAD_GUARDIAN_ASSIGN_V1,
        &entry_bytes,
    )?;

    let safe_name = sanitize_filename_segment(&record.display_name, "guardian");
    Ok(ExportedRecoveryPackageDto {
        package_bytes,
        suggested_filename: format!("recovery_share_{}.hmcrec", safe_name),
        guardian_did: record.user_id.clone(),
        guardian_display_name: record.display_name.clone(),
    })
}

/// Imports an offline `.hmcrec` `SecureContainer`, dispatching automatically on `PayloadType`:
/// - `PAYLOAD_GUARDIAN_ASSIGN_V1`: stores the ward share and produces a sealed `.hmcrec` ACK for the owner.
/// - `PAYLOAD_GUARDIAN_ACK_V1`: confirms the guardian assignment on the owner's recovery setup.
pub async fn import_recovery_package_impl(
    container_bytes: Vec<u8>,
    password: Option<&str>,
    state: &AppState,
) -> Result<ImportedRecoveryPackageDto, FrontendError> {
    let auth = state.authorize_session(crate::state::RequiredAccess::Full, password)?;
    let pw = auth.pw();
    let now_secs = crate::sync_client::current_unix_timestamp();

    let (my_identity, container, payload_type, decrypted_bytes) = state.with_session_required(
        &auth.token,
        "Active wallet changed while opening recovery package",
        |service| {
            let my_identity = service
                .with_wallet_and_identity(|_, id| id.clone())
                .map_err(FrontendError::from)?;
            let (container, payload_type, decrypted_bytes) =
                open_offline_authenticated_container(&container_bytes, &my_identity)?;
            Ok((my_identity, container, payload_type, decrypted_bytes))
        },
    )?;

    match payload_type {
        PayloadType::Generic(ref tag) if tag == PAYLOAD_GUARDIAN_ASSIGN_V1 => {
            let parsed_entry: GuardianVaultEntry = serde_json::from_slice(&decrypted_bytes)
                .map_err(|e| {
                    FrontendError::from(format!("Invalid guardian assign payload: {}", e))
                })?;
            let sender_did = parsed_entry.owner_did.clone();
            container
                .verify_container_signature(&sender_did)
                .map_err(|e| {
                    FrontendError::from(format!("Recovery package signature invalid: {}", e))
                })?;

            let (entry, owner_name, reply_drops, ack_bytes) = state.with_session_required(
                &auth.token,
                "Active wallet changed while storing guardian assignment",
                |service| {
                    let entry = verify_and_store_guardian_assign(
                        state,
                        service,
                        &sender_did,
                        &decrypted_bytes,
                        pw,
                    )
                    .map_err(|e| FrontendError::from(e.message().to_string()))?;

                    let contacts = state.load_contacts(service, pw).unwrap_or_default();
                    let owner_name = resolve_ward_display_name(
                        &entry.owner_did,
                        &entry.owner_display_name,
                        &contacts,
                    );

                    let policy = state
                        .get_or_load_security_policy(service, pw)
                        .unwrap_or_default();
                    let own_sync = crate::services::common::load_active_own_sync_descriptor(
                        state, service, pw,
                    );
                    let sync_ctx = SyncIdentityContext::from_service(service, pw)?;
                    let reply_drops: Vec<humoco_market::DropDescriptor> =
                        collect_own_reply_syncs_with_own(
                            &policy,
                            own_sync.as_ref(),
                            sync_ctx.my_prefix.as_deref(),
                        )
                        .into_iter()
                        .map(Into::into)
                        .collect();

                    let ack = GuardianVaultAck {
                        owner_did: entry.owner_did.clone(),
                        rotation_epoch: entry.rotation_epoch,
                        acked_at: now_secs,
                    };
                    let ack_raw =
                        serde_json::to_vec(&ack).map_err(|e| FrontendError::from(e.to_string()))?;
                    let ack_bytes = seal_recovery_container(
                        &my_identity,
                        &sender_did,
                        PAYLOAD_GUARDIAN_ACK_V1,
                        &ack_raw,
                    )?;

                    Ok((entry, owner_name, reply_drops, ack_bytes))
                },
            )?;

            // Best-effort enqueue ACK into PoST outbox so online sync also delivers it automatically
            {
                let _post_guard = state.post_op_lock.lock().await;
                let loaded = state.with_session(&auth.token, |service| {
                    load_post_state_with_service(service, pw)
                });
                if let Ok(Some(mut post_state)) = loaded {
                    let baseline = post_state.clone();
                    if enqueue_recovery_container_to_outbox(
                        &mut post_state,
                        &my_identity.user_id,
                        &my_identity.signing_key,
                        &sender_did,
                        ack_bytes.clone(),
                        now_secs,
                        &reply_drops,
                    )
                    .is_ok()
                    {
                        let _ = merge_and_save_post_state(
                            state,
                            &auth.token,
                            &baseline,
                            &mut post_state,
                            pw,
                        );
                    }
                }
            }

            let safe_owner = sanitize_filename_segment(&owner_name, "contact");
            Ok(ImportedRecoveryPackageDto {
                kind: "guardian_assign".to_string(),
                owner_did: Some(entry.owner_did),
                owner_name: Some(owner_name),
                ack_package_bytes: Some(ack_bytes),
                suggested_ack_filename: Some(format!("recovery_ack_{}.hmcrec", safe_owner)),
                guardian_did: None,
                confirmed_count: None,
                required_threshold: Some(entry.threshold_m),
                total_guardians: Some(entry.total_n),
            })
        }
        PayloadType::Generic(ref tag) if tag == PAYLOAD_GUARDIAN_ACK_V1 => {
            let (guardian_did, confirmed_count, required_threshold, total_guardians) = state
                .with_session_required(
                    &auth.token,
                    "Active wallet changed while recording guardian acknowledgment",
                    |service| {
                        let owner_state =
                            load_recovery_owner_state(service, pw)?.ok_or_else(|| {
                                FrontendError::from(
                                    "Social recovery is not configured for this profile."
                                        .to_string(),
                                )
                            })?;
                        let required_threshold = owner_state.threshold_m;
                        let total_guardians = owner_state.guardians.len() as u8;
                        let matching_guardian_did = owner_state
                            .guardians
                            .iter()
                            .find(|g| container.verify_container_signature(&g.user_id).is_ok())
                            .map(|g| g.user_id.clone())
                            .ok_or_else(|| {
                                FrontendError::from(
                                    "Recovery ACK signature does not match any active guardian of this profile."
                                        .to_string(),
                                )
                            })?;
                        let clamped_ts = now_secs;
                        let applied = verify_and_apply_guardian_ack(
                            state,
                            service,
                            &my_identity.user_id,
                            &matching_guardian_did,
                            &decrypted_bytes,
                            clamped_ts,
                            pw,
                        )?
                        .ok_or_else(|| {
                            FrontendError::from(
                                "Recovery acknowledgment does not match an active guardian setup on this profile."
                                    .to_string(),
                            )
                        })?;
                        Ok((applied.0, applied.1, required_threshold, total_guardians))
                    },
                )?;
            Ok(ImportedRecoveryPackageDto {
                kind: "guardian_ack".to_string(),
                owner_did: None,
                owner_name: None,
                ack_package_bytes: None,
                suggested_ack_filename: None,
                guardian_did: Some(guardian_did),
                confirmed_count: Some(confirmed_count),
                required_threshold: Some(required_threshold),
                total_guardians: Some(total_guardians),
            })
        }
        other => Err(FrontendError::from(format!(
            "Unsupported recovery package payload type: {:?}",
            other
        ))),
    }
}
