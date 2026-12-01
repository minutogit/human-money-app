use super::storage::*;
use super::*;

use human_money_core::ValidatedUserId;
use humoco_market::{
    canonicalize_owner_account_id, create_social_recovery_vault_bundle, DropDescriptor,
    GuardianVaultEntry, RecoveryKdfParams, RecoveryMasterPayload, MAX_RECOVERY_SYNC_DESCRIPTORS,
    PAYLOAD_GUARDIAN_ASSIGN_V1,
};
use tauri::Manager;

use crate::models::{
    FrontendContact, FrontendError, GuardianAssignmentRecord, GuardianAssignmentStatus,
    RecoveryOwnerState, RevokeSocialRecoveryResultDto, SetupSocialRecoveryResultDto,
};
use crate::services::{
    backup_service::sync_backup_impl,
    common::{
        are_dids_equal, collect_backup_sync_targets_with_service, load_active_own_sync_descriptor,
    },
    post_service::{collect_own_reply_syncs_with_own, sync_post_channels_impl},
};
use crate::state::AppState;

struct PreparedRecoverySetup {
    session: crate::session::SessionToken,
    contacts: Vec<FrontendContact>,
    my_identity: human_money_core::UserIdentity,
    my_profile_name: String,
    old_owner_state: Option<RecoveryOwnerState>,
    new_epoch: u32,
    now_secs: u64,
    reply_drops: Vec<DropDescriptor>,
    owner_account_id: String,
    master_payload: RecoveryMasterPayload,
    backup_descriptors: Vec<DropDescriptor>,
}

fn validate_and_normalize_guardian_dids(
    guardian_dids: &[String],
    threshold_m: u8,
) -> Result<Vec<String>, FrontendError> {
    if guardian_dids.len() < 3 || guardian_dids.len() > 16 {
        return Err(FrontendError::from(format!(
            "Number of guardians must be between 3 and 16, got {}",
            guardian_dids.len()
        )));
    }
    if threshold_m < 2 || threshold_m > guardian_dids.len() as u8 {
        return Err(FrontendError::from(format!(
            "Threshold m must be between 2 and {}, got {}",
            guardian_dids.len(),
            threshold_m
        )));
    }

    // Validate every guardian DID strictly and deduplicate by canonical Ed25519 root public key bytes
    // so two subaccounts or formatting variants of the same person cannot hold multiple shares.
    let mut normalized_guardian_dids = Vec::with_capacity(guardian_dids.len());
    let mut unique_root_keys = std::collections::HashSet::<[u8; 32]>::new();
    for did in guardian_dids {
        let trimmed = did.trim();
        let validated = ValidatedUserId::parse(trimmed).map_err(|e| {
            FrontendError::from(format!("Invalid guardian DID '{}': {}", trimmed, e))
        })?;
        let root_key_bytes = validated.public_key().to_bytes();
        if !unique_root_keys.insert(root_key_bytes) {
            return Err(FrontendError::from(format!(
                "Duplicate guardian identity in setup: {}",
                trimmed
            )));
        }
        normalized_guardian_dids.push(validated.as_str().to_string());
    }
    Ok(normalized_guardian_dids)
}

fn resolve_setup_profile_identity(
    service: &human_money_core::app_service::AppService,
    app: Option<&tauri::AppHandle>,
) -> Result<(human_money_core::UserIdentity, Option<String>, String), FrontendError> {
    let local_fallback_name = {
        let profiles = service.list_profiles().unwrap_or_default();
        if let Some(app_handle) = app {
            if let Ok(app_dir) = app_handle.path().app_data_dir() {
                let wallet_dir = app_dir.join("wallet_data");
                crate::commands::auth::resolve_active_profile_folder(service, None, &wallet_dir)
                    .ok()
                    .and_then(|folder| {
                        profiles
                            .into_iter()
                            .find(|p| p.folder_name == folder)
                            .map(|p| p.profile_name)
                    })
            } else {
                None
            }
        } else if profiles.len() == 1 {
            Some(profiles[0].profile_name.clone())
        } else {
            None
        }
    }
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty());

    service
        .with_wallet_and_identity(|w, id| {
            let pfx = human_money_core::crypto::get_prefix_from_user_id(&id.user_id)
                .map(|s| s.to_string());
            let first = w.profile.first_name.as_deref().unwrap_or("").trim();
            let last = w.profile.last_name.as_deref().unwrap_or("").trim();
            let full = format!("{} {}", first, last).trim().to_string();
            let name = if !full.is_empty() {
                full
            } else if let Some(ref local_name) = local_fallback_name {
                local_name.clone()
            } else {
                id.user_id.clone()
            };
            (id.clone(), pfx, name)
        })
        .map_err(|e| FrontendError::from(e.to_string()))
}

pub(super) fn validate_guardian_candidates(
    service: &human_money_core::app_service::AppService,
    guardian_dids: &[String],
    my_user_id: &str,
    contacts: &[FrontendContact],
) -> Result<(), FrontendError> {
    for g_did in guardian_dids {
        if are_dids_equal(g_did, my_user_id) {
            return Err(FrontendError::from(
                "Cannot assign your own identity as a recovery guardian".to_string(),
            ));
        }
        let contact = contacts
            .iter()
            .find(|c| are_dids_equal(&c.did, g_did))
            .ok_or_else(|| {
                FrontendError::from(format!("Guardian {} is not in your contacts", g_did))
            })?;
        let contact_name =
            format_contact_display_name(contact).unwrap_or_else(|| contact.did.clone());
        if contact.trust_level.unwrap_or(0) < 1 {
            return Err(FrontendError::from(format!(
                "Guardian {} does not have trust level >= 1 (Acquaintance/Bekannt)",
                contact_name
            )));
        }
        let is_offender = service
            .with_wallet(|w| {
                matches!(
                    w.check_reputation(g_did),
                    human_money_core::models::conflict::TrustStatus::KnownOffender(_)
                )
            })
            .unwrap_or(false);
        if is_offender {
            let mut details = std::collections::HashMap::new();
            details.insert("name".to_string(), contact_name.clone());
            return Err(FrontendError {
                code: "error.recovery.guardianKnownOffender".to_string(),
                message: format!("Guardian {} is flagged as KnownOffender", contact_name),
                details,
            });
        }
    }
    Ok(())
}

struct SetupServiceSnapshot {
    session: crate::session::SessionToken,
    contacts: Vec<FrontendContact>,
    my_identity: human_money_core::UserIdentity,
    my_profile_name: String,
    old_owner_state: Option<RecoveryOwnerState>,
    owner_account_id: String,
    master_payload: RecoveryMasterPayload,
}

fn read_recovery_setup_from_service(
    service: &mut human_money_core::app_service::AppService,
    password: &str,
    guardian_dids: &[String],
    state: &AppState,
    app: Option<&tauri::AppHandle>,
) -> Result<SetupServiceSnapshot, FrontendError> {
    let session = state.session_token_for_service(service)?;
    let exp = service
        .export_mnemonic(password)
        .map_err(FrontendError::from)?;
    let (phrase, lang, has_bip39_passphrase) = exp.ok_or_else(|| {
        FrontendError::from("Mnemonic phrase required to setup social recovery".to_string())
    })?;
    let contacts = state.load_contacts(service, Some(password))?;
    let (my_identity, my_prefix, my_profile_name) = resolve_setup_profile_identity(service, app)?;
    validate_guardian_candidates(service, guardian_dids, &my_identity.user_id, &contacts)?;
    let old_owner_state = load_recovery_owner_state(service, Some(password))?;

    let entropy = zeroize::Zeroizing::new(
        human_money_core::services::mnemonic::MnemonicProcessor::to_entropy(&phrase, lang)
            .map_err(|e| FrontendError::from(e.to_string()))?,
    );
    let owner_account_id =
        canonicalize_owner_account_id(&my_identity.user_id).map_err(FrontendError::from)?;
    let master_payload = RecoveryMasterPayload::new(
        &owner_account_id,
        entropy.to_vec(),
        lang,
        my_prefix,
        has_bip39_passphrase,
    );

    Ok(SetupServiceSnapshot {
        session,
        contacts,
        my_identity,
        my_profile_name,
        old_owner_state,
        owner_account_id,
        master_payload,
    })
}

fn build_prepared_recovery_setup(
    state: &AppState,
    password: &str,
    snap: SetupServiceSnapshot,
) -> Result<PreparedRecoverySetup, FrontendError> {
    let old_epoch = snap
        .old_owner_state
        .as_ref()
        .map(|s| s.rotation_epoch)
        .unwrap_or(0);
    let new_epoch = old_epoch + 1;
    let now_secs = crate::sync_client::current_unix_timestamp();

    let (security_policy, own_sync_fe, backup_descriptors) = state.with_session_required(
        &snap.session,
        "Active wallet session changed during social recovery setup",
        |service| {
            let sp = state
                .get_or_load_security_policy(service, Some(password))
                .map_err(FrontendError::from)?;
            let own = load_active_own_sync_descriptor(state, service, Some(password));
            let bd = collect_backup_sync_targets_with_service(
                state,
                service,
                Some(password),
                Some(MAX_RECOVERY_SYNC_DESCRIPTORS),
            )?;
            Ok((sp, own, bd))
        },
    )?;
    let reply_drops: Vec<DropDescriptor> = collect_own_reply_syncs_with_own(
        &security_policy,
        own_sync_fe.as_ref(),
        human_money_core::crypto::get_prefix_from_user_id(&snap.my_identity.user_id),
    )
    .into_iter()
    .map(Into::into)
    .collect();

    Ok(PreparedRecoverySetup {
        session: snap.session,
        contacts: snap.contacts,
        my_identity: snap.my_identity,
        my_profile_name: snap.my_profile_name,
        old_owner_state: snap.old_owner_state,
        new_epoch,
        now_secs,
        reply_drops,
        owner_account_id: snap.owner_account_id,
        master_payload: snap.master_payload,
        backup_descriptors,
    })
}

async fn derive_vault_entries_and_verifiers(
    prepared: &PreparedRecoverySetup,
    total_n: u8,
    threshold_m: u8,
    question_ids: [u8; 3],
    answers: [String; 3],
    kdf_params: &RecoveryKdfParams,
) -> Result<(Vec<GuardianVaultEntry>, Option<[[u8; 32]; 3]>), FrontendError> {
    let kdf_signing_key = prepared.my_identity.signing_key.clone();
    let kdf_owner_id = prepared.owner_account_id.clone();
    let kdf_profile_name = prepared.my_profile_name.clone();
    let kdf_backup_descriptors = prepared.backup_descriptors.clone();
    let kdf_params_for_task = kdf_params.clone();
    let kdf_master_payload = prepared.master_payload.clone();
    let new_epoch = prepared.new_epoch;
    let now_secs = prepared.now_secs;

    tokio::task::spawn_blocking(move || {
        let ans_refs = [
            answers[0].as_str(),
            answers[1].as_str(),
            answers[2].as_str(),
        ];
        let entries = create_social_recovery_vault_bundle(
            &kdf_signing_key,
            &kdf_owner_id,
            &kdf_profile_name,
            new_epoch,
            threshold_m,
            total_n,
            &question_ids,
            &ans_refs,
            &kdf_params_for_task,
            &kdf_master_payload,
            &kdf_backup_descriptors,
            now_secs,
        )
        .map_err(FrontendError::from)?;

        let verifiers = humoco_market::compute_rehearsal_verifiers(
            &kdf_owner_id,
            new_epoch,
            &question_ids,
            &ans_refs,
            &kdf_params_for_task,
        )
        .map_err(FrontendError::from)?;
        Ok::<_, FrontendError>((entries, Some(verifiers)))
    })
    .await
    .map_err(|e| FrontendError::from(format!("Recovery setup KDF task failed: {}", e)))?
}

#[allow(clippy::too_many_arguments)]
async fn commit_recovery_setup_state(
    state: &AppState,
    prepared: &PreparedRecoverySetup,
    password: &str,
    guardian_dids: &[String],
    threshold_m: u8,
    question_ids: [u8; 3],
    kdf_params: &RecoveryKdfParams,
    entries: &[GuardianVaultEntry],
    answer_verifiers: Option<[[u8; 32]; 3]>,
) -> Result<(), FrontendError> {
    let _post_guard = state.post_op_lock.lock().await;
    let mut post_state = state.with_session_required(
        &prepared.session,
        "Active wallet session changed before writing recovery outbox",
        |service| {
            crate::services::post_service::load_post_state_with_service(service, Some(password))
        },
    )?;
    let baseline = post_state.clone();

    // Send revoke to any old guardians being removed
    if let Some(ref old) = prepared.old_owner_state {
        let removed_dids: Vec<String> = old
            .guardians
            .iter()
            .filter(|old_g| {
                !guardian_dids
                    .iter()
                    .any(|d| are_dids_equal(d, &old_g.user_id))
            })
            .map(|old_g| old_g.user_id.clone())
            .collect();
        enqueue_guardian_revocations(
            &mut post_state,
            &prepared.my_identity,
            &prepared.owner_account_id,
            prepared.new_epoch,
            removed_dids,
            prepared.now_secs,
            &prepared.reply_drops,
        );
    }

    let mut assignment_records = Vec::with_capacity(guardian_dids.len());
    for (i, g_did) in guardian_dids.iter().enumerate() {
        let entry = &entries[i];
        let entry_bytes =
            serde_json::to_vec(entry).map_err(|e| FrontendError::from(e.to_string()))?;
        let container_bytes = seal_recovery_container(
            &prepared.my_identity,
            g_did,
            PAYLOAD_GUARDIAN_ASSIGN_V1,
            &entry_bytes,
        )?;
        enqueue_recovery_container_to_outbox(
            &mut post_state,
            &prepared.my_identity.user_id,
            &prepared.my_identity.signing_key,
            g_did,
            container_bytes,
            prepared.now_secs,
            &prepared.reply_drops,
        )?;

        let display_name = prepared
            .contacts
            .iter()
            .find(|c| are_dids_equal(&c.did, g_did))
            .and_then(format_contact_display_name)
            .unwrap_or_else(|| g_did.clone());

        assignment_records.push(GuardianAssignmentRecord {
            user_id: g_did.clone(),
            display_name,
            share_index: entry.share.index,
            status: GuardianAssignmentStatus::Pending,
            assigned_at: prepared.now_secs,
            sealed_entry: entry.clone(),
        });
    }

    let new_owner_state = RecoveryOwnerState {
        rotation_epoch: prepared.new_epoch,
        threshold_m,
        question_ids,
        guardians: assignment_records,
        emergency_sheet_confirmed_at: prepared
            .old_owner_state
            .as_ref()
            .and_then(|s| s.emergency_sheet_confirmed_at),
        answer_verifiers,
        rehearsal_stage: 0,
        next_rehearsal_at: Some(prepared.now_secs.saturating_add(REHEARSAL_INTERVAL_SECS[0])),
        rehearsal_kdf_m_kib: kdf_params.m_kib,
        rehearsal_kdf_t_cost: kdf_params.t_cost,
    };

    save_post_and_recovery_owner_atomic(
        state,
        &prepared.session,
        &baseline,
        &mut post_state,
        &new_owner_state,
        Some(password),
        "Active wallet changed before recovery setup could be saved",
    )
}

#[allow(clippy::too_many_arguments)]
pub async fn setup_social_recovery_guardians_with_params(
    password: String,
    guardian_dids: Vec<String>,
    threshold_m: u8,
    question_ids: [u8; 3],
    answers: [String; 3],
    kdf_params: RecoveryKdfParams,
    state: &AppState,
    app: Option<&tauri::AppHandle>,
) -> Result<SetupSocialRecoveryResultDto, FrontendError> {
    let guardian_dids = validate_and_normalize_guardian_dids(&guardian_dids, threshold_m)?;

    // Serialize concurrent setup/revocation operations under `recovery_op_lock` BEFORE reading epoch & committing.
    let (new_epoch, guardians_count, setup_session) = {
        let _recovery_guard = state.recovery_op_lock.lock().await;
        let snap = {
            let mut service =
                state.authorize_and_lock(crate::state::RequiredAccess::Full, Some(&password))?;
            read_recovery_setup_from_service(&mut service, &password, &guardian_dids, state, app)?
        };
        let prepared = build_prepared_recovery_setup(state, &password, snap)?;
        let (entries, answer_verifiers) = derive_vault_entries_and_verifiers(
            &prepared,
            guardian_dids.len() as u8,
            threshold_m,
            question_ids,
            answers,
            &kdf_params,
        )
        .await?;

        commit_recovery_setup_state(
            state,
            &prepared,
            &password,
            &guardian_dids,
            threshold_m,
            question_ids,
            &kdf_params,
            &entries,
            answer_verifiers,
        )
        .await?;

        (prepared.new_epoch, guardian_dids.len(), prepared.session)
    };

    if !state.is_generation_current(setup_session.generation) {
        return Err(FrontendError::from(
            "Active wallet session changed before recovery sync could run".to_string(),
        ));
    }
    let post_sync_result =
        match sync_post_channels_impl(app, None, None, Some(password.clone()), state).await {
            Ok(res) => res,
            Err(err) => crate::models::FrontendPostSyncResult {
                errors: vec![err.message],
                ..Default::default()
            },
        };
    let backup_sync_result = if state.is_generation_current(setup_session.generation) {
        match app {
            Some(handle) => sync_backup_impl(Some(password), None, state, handle)
                .await
                .ok(),
            None => None,
        }
    } else {
        None
    };

    Ok(SetupSocialRecoveryResultDto {
        rotation_epoch: new_epoch,
        threshold_m,
        guardians_count,
        post_sync_result,
        backup_sync_result,
    })
}

pub async fn revoke_social_recovery_impl(
    password: Option<String>,
    state: &AppState,
    app: Option<&tauri::AppHandle>,
) -> Result<RevokeSocialRecoveryResultDto, FrontendError> {
    let (new_epoch, revoked_count, revoke_session) = {
        let _recovery_guard = state.recovery_op_lock.lock().await;
        let (session, my_identity, old_guardians, old_epoch, emergency_confirmed) = {
            let mut service = state
                .authorize_and_lock(crate::state::RequiredAccess::Full, password.as_deref())?;
            let session = state.session_token_for_service(&service)?;
            let owner =
                load_recovery_owner_state(&mut service, password.as_deref())?.unwrap_or_default();
            let id = service
                .with_wallet_and_identity(|_w, i| i.clone())
                .map_err(FrontendError::from)?;
            (
                session,
                id,
                owner.guardians,
                owner.rotation_epoch,
                owner.emergency_sheet_confirmed_at,
            )
        };

        let new_epoch = old_epoch + 1;
        let now_secs = crate::sync_client::current_unix_timestamp();
        let (security_policy, own_sync_fe) = state.with_session_required(
            &session,
            "Active wallet session changed before recovery revocation could load policy",
            |service| {
                let sp = state
                    .get_or_load_security_policy(service, password.as_deref())
                    .map_err(FrontendError::from)?;
                let own = load_active_own_sync_descriptor(state, service, password.as_deref());
                Ok((sp, own))
            },
        )?;
        let reply_drops: Vec<DropDescriptor> = collect_own_reply_syncs_with_own(
            &security_policy,
            own_sync_fe.as_ref(),
            human_money_core::crypto::get_prefix_from_user_id(&my_identity.user_id),
        )
        .into_iter()
        .map(Into::into)
        .collect();
        let revoked_count = old_guardians.len();
        let owner_account_id =
            canonicalize_owner_account_id(&my_identity.user_id).map_err(FrontendError::from)?;

        {
            let _post_guard = state.post_op_lock.lock().await;
            let mut post_state = state.with_session_required(
                &session,
                "Active wallet session changed before loading post state for recovery revocation",
                |service| {
                    crate::services::post_service::load_post_state_with_service(
                        service,
                        password.as_deref(),
                    )
                },
            )?;
            let baseline = post_state.clone();

            enqueue_guardian_revocations(
                &mut post_state,
                &my_identity,
                &owner_account_id,
                new_epoch,
                old_guardians.into_iter().map(|g| g.user_id),
                now_secs,
                &reply_drops,
            );

            let updated_owner_state = RecoveryOwnerState {
                rotation_epoch: new_epoch,
                emergency_sheet_confirmed_at: emergency_confirmed,
                ..Default::default()
            };

            save_post_and_recovery_owner_atomic(
                state,
                &session,
                &baseline,
                &mut post_state,
                &updated_owner_state,
                password.as_deref(),
                "Active wallet changed before recovery revocation could be saved",
            )?;
        }

        (new_epoch, revoked_count, session)
    };

    if !state.is_generation_current(revoke_session.generation) {
        return Err(FrontendError::from(
            "Active wallet session changed before recovery revocation sync could run".to_string(),
        ));
    }
    let post_sync_result =
        match sync_post_channels_impl(app, None, None, password.clone(), state).await {
            Ok(res) => res,
            Err(err) => crate::models::FrontendPostSyncResult {
                errors: vec![err.message],
                ..Default::default()
            },
        };
    let backup_sync_result = if state.is_generation_current(revoke_session.generation) {
        match app {
            Some(handle) => sync_backup_impl(password, None, state, handle).await.ok(),
            None => None,
        }
    } else {
        None
    };

    Ok(RevokeSocialRecoveryResultDto {
        rotation_epoch: new_epoch,
        revoked_guardians_count: revoked_count,
        post_sync_result,
        backup_sync_result,
    })
}
