use chrono::Utc;
use human_money_core::humoco_proto::decode_hex_fixed;
use uuid::Uuid;

use crate::l2_lifecycle::{
    discover_anchor_manifest, lifecycle_err, FrontendAnchorDiscoveryDto, FrontendClaimBundleDto,
};
use crate::models::{
    FrontendError, FrontendLockProtectionOverviewDto, FrontendVoucherL2StatusDto, TransactionRecord,
};
use crate::services::l2_anchor_service;
use crate::state::{AppState, RequiredAccess};
use crate::sync_client;

const MAX_DISCOVERY_GUARANTOR_DIDS: usize = 20;

#[tauri::command]
pub fn get_lock_protection_overview(
    standard_toml: Option<String>,
    validity_duration: Option<String>,
    state: tauri::State<AppState>,
) -> Result<FrontendLockProtectionOverviewDto, FrontendError> {
    l2_anchor_service::get_lock_protection_overview_impl(
        standard_toml.as_deref(),
        validity_duration.as_deref(),
        &state,
    )
}

#[tauri::command]
pub fn set_lock_server_trust(
    admin_pub: String,
    trusted: bool,
    password: Option<String>,
    state: tauri::State<AppState>,
) -> Result<FrontendLockProtectionOverviewDto, FrontendError> {
    l2_anchor_service::set_lock_server_trust_impl(admin_pub, trusted, password, &state)
}

#[tauri::command]
pub async fn refresh_lock_servers(
    password: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<FrontendLockProtectionOverviewDto, FrontendError> {
    l2_anchor_service::refresh_lock_servers_impl(password, &state).await
}

#[tauri::command]
pub async fn prewarm_l2_checkout(state: tauri::State<'_, AppState>) -> Result<(), FrontendError> {
    l2_anchor_service::prewarm_l2_checkout_impl(&state).await
}

#[tauri::command]
pub async fn check_voucher_l2_status(
    local_instance_id: String,
    password: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<FrontendVoucherL2StatusDto, FrontendError> {
    l2_anchor_service::check_voucher_l2_status_impl(local_instance_id, password, &state).await
}

pub(crate) async fn discover_anchor_manifest_cmd_impl(
    anchor_id_hex: String,
    creator_did: Option<String>,
    guarantor_dids: Vec<String>,
    password: Option<String>,
    state: &AppState,
) -> Result<Option<FrontendAnchorDiscoveryDto>, FrontendError> {
    let (session, resolved_pw) =
        state.authorize_and_begin_session_secret(RequiredAccess::Unlocked, password.as_deref())?;
    if guarantor_dids.len() > MAX_DISCOVERY_GUARANTOR_DIDS {
        return Err(lifecycle_err(format!(
            "Too many guarantor DIDs for discovery (max {})",
            MAX_DISCOVERY_GUARANTOR_DIDS
        )));
    }
    let anchor_id = decode_hex_fixed::<32>(anchor_id_hex.trim()).map_err(lifecycle_err)?;
    let client = sync_client::create_sync_probe_client();
    let found = discover_anchor_manifest(
        state,
        &session,
        &client,
        &anchor_id,
        creator_did.as_deref(),
        &guarantor_dids,
        resolved_pw.as_deref().map(String::as_str),
    )
    .await?;

    Ok(found.map(|m| FrontendAnchorDiscoveryDto {
        anchor_id: hex::encode(anchor_id),
        revision: m.revision,
        threshold: m.threshold,
        server_count: m.servers.len(),
        reduced_guarantor_protection: m.has_reduced_cosigner_protection().unwrap_or(false),
        manifest_json: serde_json::to_string_pretty(&m).unwrap_or_default(),
    }))
}

#[tauri::command]
pub async fn discover_anchor_manifest_cmd(
    anchor_id_hex: String,
    creator_did: Option<String>,
    guarantor_dids: Vec<String>,
    password: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<FrontendAnchorDiscoveryDto>, FrontendError> {
    discover_anchor_manifest_cmd_impl(
        anchor_id_hex,
        creator_did,
        guarantor_dids,
        password,
        state.inner(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_guarantor_claim_bundle_impl(
    app: Option<&tauri::AppHandle>,
    local_instance_id: String,
    guarantor_id: String,
    amount: String,
    standard_toml: String,
    notes: Option<String>,
    deposit_to_post: Option<bool>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendClaimBundleDto, FrontendError> {
    let validated_guarantor =
        human_money_core::ValidatedUserId::parse(&guarantor_id).map_err(FrontendError::from)?;
    let guarantor_id = validated_guarantor.into_string();
    let normalized_amount = amount.trim().replace(',', ".");
    let parsed_std =
        human_money_core::models::voucher_standard_definition::VoucherStandardDefinition::from_toml(
            &standard_toml,
        )
        .ok()
        .map(|(def, _)| def);
    let balances_are_summable = parsed_std
        .as_ref()
        .map(|def| def.immutable.features.balances_are_summable)
        .unwrap_or(true);
    let (res, intents, pow_bits, session, resolved_pw) = {
        let mut reconciled_pw: Option<zeroize::Zeroizing<String>> = None;
        let mut expected_session: Option<crate::session::SessionToken> = None;
        let mut attempted_reconcile = false;
        loop {
            let step = {
                let pw_lookup = reconciled_pw
                    .as_deref()
                    .map(String::as_str)
                    .or(password.as_deref());
                let (mut service, fresh_pw) =
                    state.authorize_and_lock_secret(RequiredAccess::DailyPay, pw_lookup)?;
                if let Some(ref prev_session) = expected_session {
                    if !state.is_session_current(prev_session, &service) {
                        return Err(FrontendError::from(
                            "Wallet session changed before guarantor claim could complete"
                                .to_string(),
                        ));
                    }
                }
                let resolved_pw = fresh_pw.or_else(|| reconciled_pw.take());
                let session = state.session_token_for_service(&service)?;
                let blocking_intent_ids = if attempted_reconcile {
                    std::collections::HashSet::new()
                } else {
                    crate::intent_reconciliation::collect_blocking_unresolved_intent_ids(
                        &service,
                        &[local_instance_id.as_str()],
                    )
                };
                if !blocking_intent_ids.is_empty() {
                    attempted_reconcile = true;
                    Err((session, resolved_pw, blocking_intent_ids))
                } else {
                    let pw = resolved_pw.as_deref().map(String::as_str);

                    let preflight = crate::services::preflight::ValueOutflowPreflight {
                        require_restore_reconciled: true,
                        check_known_offender_dids: &[guarantor_id.as_str()],
                        check_blocking_intent_local_ids: &[local_instance_id.as_str()],
                        check_anchor_id_quorum_health: None,
                        preverified_anchor_manifest: None,
                    };
                    crate::services::preflight::run_value_outflow_preflight(
                        state,
                        &mut service,
                        pw,
                        &preflight,
                    )?;

                    let lifecycle = state
                        .get_or_load_internal_lifecycle(&mut service, pw)
                        .map_err(FrontendError::from)?;

                    let pow_bits = service
                        .with_wallet(|w| {
                            w.get_voucher_instance(&local_instance_id)
                    .and_then(|inst| inst.voucher.layer2_anchor)
                    .and_then(|aid| w.profile.l2_anchor_manifests.get(&hex::encode(aid)))
                    .map(|m| {
                        crate::services::common::max_pow_base_bits_for_servers(
                            &lifecycle,
                            m.servers.iter().map(|s| s.lock_pub),
                        )
                    })
                    .unwrap_or(human_money_core::humoco_proto::crypto::DEFAULT_LOCK_POW_BASE_BITS)
                        })
                        .map_err(FrontendError::from)?;

                    let baseline_history = state
                        .load_history_from_disk(&mut service, pw)
                        .map_err(FrontendError::from)?;
                    let baseline_outgoing = crate::state::load_outgoing_bundles(&mut service, pw)?;
                    let next_history_cell = std::cell::RefCell::new(None::<Vec<TransactionRecord>>);
                    let next_outgoing_cell =
                        std::cell::RefCell::new(None::<crate::models::StoredOutgoingBundles>);

                    let (res, intent_opt) = service
                        .create_guarantor_claim_bundle_with_companions(
                            &local_instance_id,
                            &guarantor_id,
                            &normalized_amount,
                            &standard_toml,
                            None,
                            notes.clone(),
                            human_money_core::L2TransferMode::DurableIntent(pow_bits),
                            pw,
                            |(claim_res, _intent_opt), wallet| {
                                let mut summary_builder =
                                    human_money_core::wallet::types::TransferSummaryBuilder::default();
                                let mut countable_items = std::collections::HashMap::new();
                                if claim_res.involved_sources_details.is_empty() {
                                    countable_items.insert("Claim".to_string(), 1);
                                } else {
                                    for detail in &claim_res.involved_sources_details {
                                        let inst_opt =
                                            wallet.get_voucher_instance(&detail.local_instance_id);
                                        let std_uuid = inst_opt
                                            .map(|i| i.voucher.voucher_standard.uuid.as_str())
                                            .filter(|u| !u.is_empty())
                                            .or_else(|| {
                                                parsed_std
                                                    .as_ref()
                                                    .map(|d| d.immutable.identity.uuid.as_str())
                                            })
                                            .unwrap_or(detail.standard_uuid.as_str());
                                        let is_test = inst_opt
                                            .map(|i| i.voucher.non_redeemable_test_voucher)
                                            .unwrap_or(detail.is_test_voucher);
                                        summary_builder.add_voucher_entry(
                                            std_uuid,
                                            is_test,
                                            detail.display_currency.clone(),
                                            &detail.amount,
                                            balances_are_summable,
                                        )?;
                                    }
                                }
                                let built_summary = summary_builder.build();
                                let summable_amounts = built_summary.summable_amounts;
                                if !claim_res.involved_sources_details.is_empty() {
                                    countable_items = built_summary.countable_items;
                                }

                                let record = TransactionRecord {
                                    id: Uuid::new_v4().to_string(),
                                    direction: "sent".to_string(),
                                    recipient_id: guarantor_id.clone(),
                                    sender_id: wallet.get_user_id().to_string(),
                                    timestamp: Utc::now().to_rfc3339(),
                                    summable_amounts,
                                    countable_items,
                                    involved_vouchers: vec![local_instance_id.clone()],
                                    involved_sources_details: Some(
                                        claim_res
                                            .involved_sources_details
                                            .iter()
                                            .cloned()
                                            .map(Into::into)
                                            .collect(),
                                    ),
                                    bundle_data: Vec::new(),
                                    bundle_id: claim_res.bundle_id.clone(),
                                    notes: notes.clone(),
                                    sender_profile_name: None,
                                    acknowledged_at: None,
                                };
                                let batch =
                                    crate::state::prepare_outgoing_history_and_bundle_companions(
                                        &baseline_history,
                                        &baseline_outgoing,
                                        vec![(record, claim_res.bundle_bytes.clone())],
                                    )
                                    .map_err(|e| {
                                        human_money_core::Error::Storage(
                                            human_money_core::StorageError::InvalidFormat(
                                                e.message,
                                            ),
                                        )
                                    })?;
                                *next_history_cell.borrow_mut() = Some(batch.history);
                                *next_outgoing_cell.borrow_mut() = Some(batch.outgoing);
                                Ok(batch.blobs)
                            },
                        )
                        .map_err(FrontendError::from)?;

                    if let Some(archive) =
                        app.and_then(|a| crate::services::common::open_wallet_archive(a, &service))
                    {
                        if let Ok((std_def, _)) =
                human_money_core::models::voucher_standard_definition::VoucherStandardDefinition::from_toml(
                    &standard_toml,
                )
            {
                let _ = service.with_wallet(|w| {
                    let user_id = w.get_user_id().to_string();
                    let claimed_voucher_ids: std::collections::HashSet<&str> = res
                        .involved_sources_details
                        .iter()
                        .map(|d| d.voucher_id.as_str())
                        .collect();
                    for inst in w.voucher_store.vouchers.values() {
                        if claimed_voucher_ids.contains(inst.voucher.voucher_id.as_str())
                            && inst
                                .voucher
                                .transactions
                                .last()
                                .is_some_and(|t| t.t_type == "claim")
                        {
                            if let Err(err) =
                                human_money_core::archive::FileVoucherArchive::archive_voucher(
                                    &archive,
                                    &inst.voucher,
                                    &user_id,
                                    &std_def,
                                )
                            {
                                log::warn!(
                                    "Forensic archiving failed for claimed voucher {} (best effort): {}",
                                    inst.voucher.voucher_id,
                                    err
                                );
                            }
                        }
                    }
                });
            }
                    }

                    if let Some(next_hist) = next_history_cell.into_inner() {
                        state.write_cache_slot_for_service(
                            &service,
                            |c| &mut c.history,
                            Some(next_hist),
                        );
                    }
                    if let Some(next_out) = next_outgoing_cell.into_inner() {
                        state.write_cache_slot_for_service(
                            &service,
                            |c| &mut c.outgoing_bundles,
                            Some(next_out),
                        );
                    }
                    if let Err(e) = state.refresh_events_cache(&mut service, pw) {
                        log::warn!(
                            "Guarantor claim committed; event cache refresh failed: {}",
                            e
                        );
                    }

                    let intents = intent_opt.into_iter().collect::<Vec<_>>();
                    Ok((res, intents, pow_bits, session, resolved_pw))
                }
            };
            match step {
                Ok(done) => break done,
                Err((session, resolved_pw, blocking_intent_ids)) => {
                    expected_session = Some(session.clone());
                    let _ = crate::intent_reconciliation::reconcile_blocking_intents_for_ids(
                        state,
                        &session,
                        resolved_pw.as_deref().map(String::as_str),
                        &blocking_intent_ids,
                    )
                    .await;
                    reconciled_pw = resolved_pw;
                }
            }
        }
    };

    if !intents.is_empty() {
        if let Err(err) = crate::services::preflight::dispatch_l2_send_intents(
            state,
            &session,
            &intents,
            pow_bits,
            resolved_pw.as_deref().map(String::as_str),
        )
        .await
        {
            log::warn!(
                "Guarantor claim L1 committed ({}); L2 intent dispatch pending: {}",
                res.bundle_id,
                err.message
            );
        }
    }

    let (post_deposit, post_deposit_error) = if deposit_to_post.unwrap_or(false) {
        match crate::services::post_service::deposit_transfer_to_post_with_session(
            &session,
            res.bundle_id.clone(),
            resolved_pw.as_deref().map(String::as_str),
            state,
        )
        .await
        {
            Ok(dep) => (Some(dep), None),
            Err(err) => (
                None,
                Some(crate::services::post_service::format_post_deposit_error(
                    err,
                )),
            ),
        }
    } else {
        (None, None)
    };

    Ok(FrontendClaimBundleDto {
        bundle_data: res.bundle_bytes,
        bundle_id: res.bundle_id,
        guarantor_id,
        claimed_amount: normalized_amount,
        post_deposit,
        post_deposit_error,
    })
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn create_guarantor_claim_bundle(
    app: tauri::AppHandle,
    local_instance_id: String,
    guarantor_id: String,
    amount: String,
    standard_toml: String,
    notes: Option<String>,
    deposit_to_post: Option<bool>,
    password: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<FrontendClaimBundleDto, FrontendError> {
    create_guarantor_claim_bundle_impl(
        Some(&app),
        local_instance_id,
        guarantor_id,
        amount,
        standard_toml,
        notes,
        deposit_to_post,
        password,
        &state,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{InternalLifecycleState, SecurityPolicy};
    use crate::test_support::{
        create_test_state, setup_test_app, temp_test_dir, ALICE_PHRASE, BOB_PHRASE, CHARLIE_PHRASE,
    };
    use human_money_core::models::profile::PublicProfile;
    use human_money_core::models::voucher::{NewVoucherData, ValueDefinition};
    use human_money_core::models::voucher_standard_definition::VoucherStandardDefinition;
    use human_money_core::wallet::Wallet;
    use human_money_core::{test_utils, SecondaryScope};

    struct TempDirGuard(std::path::PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            Self(temp_test_dir(label))
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            if self.0.exists() {
                if let Err(err) = std::fs::remove_dir_all(&self.0) {
                    eprintln!(
                        "TempDirGuard cleanup failed for {}: {}",
                        self.0.display(),
                        err
                    );
                }
            }
        }
    }

    fn create_claimable_guarantor_voucher(
        base_dir: &std::path::Path,
        pw: &str,
        summable: bool,
    ) -> (AppState, String, String, String) {
        let mut svc_alice = setup_test_app(&base_dir.join("alice"), "Alice", ALICE_PHRASE, pw);
        let mut svc_bob = setup_test_app(&base_dir.join("bob"), "Bob", BOB_PHRASE, pw);
        let alice_id = svc_alice
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let bob_id = svc_bob
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let base_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let (base_def, _) = VoucherStandardDefinition::from_toml(&base_toml).unwrap();
        let std_toml = if summable {
            assert!(base_def.immutable.features.balances_are_summable);
            base_toml
        } else {
            let (non_summable_def, _) = test_utils::create_custom_standard(&base_def, |s| {
                s.immutable.features.balances_are_summable = false;
            });
            let old_sig = &base_def.signature.as_ref().unwrap().signature;
            let new_sig = &non_summable_def.signature.as_ref().unwrap().signature;
            base_toml
                .replace(
                    "balances_are_summable = true",
                    "balances_are_summable = false",
                )
                .replace(old_sig, new_sig)
        };
        let (parsed_check, _) = VoucherStandardDefinition::from_toml(&std_toml).unwrap();
        assert_eq!(
            parsed_check.immutable.features.balances_are_summable,
            summable
        );

        let voucher = svc_alice
            .create_new_voucher(
                &std_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(alice_id.clone()),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "100".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();

        // Bob signs as guarantor and Alice attaches the detached signature
        let bob_sig_bundle = svc_bob
            .create_detached_signature_response_bundle(
                &voucher,
                "guarantor",
                None,
                None,
                human_money_core::ContainerConfig::TargetDid(
                    alice_id.clone(),
                    human_money_core::PrivacyMode::TrialDecryption,
                ),
                Some(pw),
            )
            .unwrap();
        let standards = std::collections::HashMap::from([(
            parsed_check.immutable.identity.uuid,
            std_toml.clone(),
        )]);
        svc_alice
            .process_and_attach_signature(&bob_sig_bundle, &standards, None, Some(pw))
            .unwrap();

        let creator_local_id = Wallet::calculate_local_instance_id(&voucher, &alice_id).unwrap();
        let mut svc_charlie =
            setup_test_app(&base_dir.join("charlie"), "Charlie", CHARLIE_PHRASE, pw);
        let charlie_id = svc_charlie
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let to_charlie = svc_alice
            .create_transfer_bundle(
                human_money_core::wallet::MultiTransferRequest {
                    recipient_id: charlie_id,
                    sources: vec![human_money_core::wallet::SourceTransfer {
                        local_instance_id: creator_local_id,
                        amount_to_send: "100".into(),
                    }],
                    use_privacy_mode: Some(false),
                    ..Default::default()
                },
                &standards,
                None,
                Some(pw),
            )
            .unwrap();
        let recv = svc_charlie
            .receive_bundle(&to_charlie.bundle_bytes, &standards, None, Some(pw), false)
            .unwrap();
        let local_id = recv.involved_vouchers.into_iter().next().unwrap();
        (create_test_state(svc_charlie), local_id, bob_id, std_toml)
    }

    #[tokio::test]
    async fn test_restore_reconcile_blocks_guarantor_claim_until_cleared() {
        let dir_guard = TempDirGuard::new("l2_preflight_restore_reconcile");
        let pw = "TestPassword123!";
        let svc_alice = setup_test_app(&dir_guard.path().join("alice"), "Alice", ALICE_PHRASE, pw);
        let alice_state = create_test_state(svc_alice);
        let svc_bob = setup_test_app(&dir_guard.path().join("bob"), "Bob", BOB_PHRASE, pw);
        let bob_did = svc_bob
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let ft_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();

        {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .save_security_policy(
                    &mut s,
                    SecurityPolicy {
                        session_timeout_seconds: 300,
                        ..Default::default()
                    },
                    Some(pw),
                )
                .unwrap();
            alice_state
                .save_internal_lifecycle(
                    &mut s,
                    InternalLifecycleState {
                        pending_restore_l2_reconciliation: true,
                        ..Default::default()
                    },
                    Some(pw),
                )
                .unwrap();
        }

        let claim_err = create_guarantor_claim_bundle_impl(
            None,
            "nonexistent-lid".into(),
            bob_did.clone(),
            "10.00".into(),
            ft_toml.clone(),
            None,
            None,
            Some(pw.into()),
            &alice_state,
        )
        .await
        .unwrap_err();
        assert!(
            claim_err
                .message
                .contains("einmaliger Online-Sicherheitsabgleich erforderlich"),
            "unexpected claim err: {:?}",
            claim_err
        );

        // Positive baseline: clearing pending_restore_l2_reconciliation advances past preflight to voucher lookup
        {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .save_internal_lifecycle(
                    &mut s,
                    InternalLifecycleState {
                        pending_restore_l2_reconciliation: false,
                        ..Default::default()
                    },
                    Some(pw),
                )
                .unwrap();
        }
        let cleared_err = create_guarantor_claim_bundle_impl(
            None,
            "nonexistent-lid".into(),
            bob_did,
            "10.00".into(),
            ft_toml,
            None,
            None,
            Some(pw.into()),
            &alice_state,
        )
        .await
        .unwrap_err();
        assert!(
            !cleared_err.message.contains("Sicherheitsabgleich")
                && cleared_err.message.contains("nonexistent-lid"),
            "clearing reconcile flag must pass preflight and fail at voucher lookup, got: {:?}",
            cleared_err
        );
    }

    #[test]
    fn test_dailypay_rejects_set_lock_server_trust_until_master_password() {
        let dir_guard = TempDirGuard::new("l2_dailypay_trust_gate");
        let pw = "TestPassword123!";
        let svc_bob = setup_test_app(&dir_guard.path().join("bob"), "Bob", BOB_PHRASE, pw);
        let bob_state = create_test_state(svc_bob);

        // DailyPay secondary session MUST be rejected by set_lock_server_trust_impl (Full required)
        {
            let mut s = bob_state.service.lock().unwrap();
            let folder = s.list_profiles().unwrap()[0].folder_name.clone();
            s.enable_secondary_auth(pw, "123456", SecondaryScope::DailyPay)
                .unwrap();
            s.logout();
            let mode = s
                .login_with_secondary(&folder, "123456", false, "device-drops-test".into())
                .unwrap();
            assert_eq!(mode, human_money_core::AccessMode::DailyPay);
        }
        let daily_err = l2_anchor_service::set_lock_server_trust_impl(
            "11".repeat(32),
            false,
            Some("123456".into()),
            &bob_state,
        )
        .unwrap_err();
        assert_eq!(daily_err.code, "error.auth.insufficientAccessMode");

        // Positive baseline: supplying the master password elevates and succeeds
        let overview = l2_anchor_service::set_lock_server_trust_impl(
            "11".repeat(32),
            false,
            Some(pw.into()),
            &bob_state,
        )
        .expect("master password must authorize Full-access trust update from DailyPay");
        assert_eq!(overview.status, "none");
        assert!(overview.servers.is_empty());
    }

    #[test]
    fn test_h2_ram_signing_commands_fail_closed_when_session_locked() {
        let dir_guard = TempDirGuard::new("l2_h2_test");
        let pw = "StrongTestPassword123!";
        let mut bob_service = setup_test_app(&dir_guard.path().join("bob"), "Bob", BOB_PHRASE, pw);
        bob_service.lock_session();
        let bob_state = create_test_state(bob_service);

        let trust_err =
            l2_anchor_service::set_lock_server_trust_impl("11".repeat(32), false, None, &bob_state)
                .unwrap_err();
        assert_eq!(trust_err.code, "error.auth.sessionNotActive");

        // Explicit valid master password authorizes while session stays locked.
        let overview = l2_anchor_service::set_lock_server_trust_impl(
            "11".repeat(32),
            false,
            Some(pw.into()),
            &bob_state,
        )
        .expect("master password must authorize locked session");
        assert_eq!(overview.status, "none");
        assert_eq!(overview.ready_trusted_count, 0);
        assert!(overview.servers.is_empty());
    }

    #[tokio::test]
    async fn test_s04_f7_discover_anchor_manifest_rejects_excessive_guarantors() {
        let dir_guard = TempDirGuard::new("s04_f7_discover_limit");
        let pw = "StrongTestPassword123!";
        let svc = setup_test_app(&dir_guard.path().join("alice"), "Alice", ALICE_PHRASE, pw);
        let state = create_test_state(svc);

        // Positive boundary: MAX_DISCOVERY_GUARANTOR_DIDS (20) passes guarantor cap and fails hex decode
        let exact_cap: Vec<String> = (0..MAX_DISCOVERY_GUARANTOR_DIDS)
            .map(|i| format!("did:key:z6MkgGuarantor{:02}", i))
            .collect();
        let ok_cap_err = discover_anchor_manifest_cmd_impl(
            "not-hex".into(),
            None,
            exact_cap,
            Some(pw.to_string()),
            &state,
        )
        .await
        .unwrap_err();
        assert!(
            ok_cap_err.message.contains("invalid hex length")
                && !ok_cap_err.message.contains("Too many guarantor DIDs"),
            "exact 20-guarantor boundary must pass cap check and reach hex decode, got: {:?}",
            ok_cap_err
        );

        // Exceeding MAX_DISCOVERY_GUARANTOR_DIDS (21) with identical bad hex must fail BEFORE hex decode
        let too_many: Vec<String> = (0..=MAX_DISCOVERY_GUARANTOR_DIDS)
            .map(|i| format!("did:key:z6MkgGuarantor{:02}", i))
            .collect();
        let err = discover_anchor_manifest_cmd_impl(
            "not-hex".into(),
            None,
            too_many,
            Some(pw.to_string()),
            &state,
        )
        .await
        .unwrap_err();
        assert_eq!(
            err.message,
            format!(
                "Too many guarantor DIDs for discovery (max {})",
                MAX_DISCOVERY_GUARANTOR_DIDS
            )
        );
    }

    #[tokio::test]
    async fn test_s04_f10_guarantor_claim_non_summable_standard_records_countable_items() {
        let dir_guard = TempDirGuard::new("s04_f10_claim_countable");
        let pw = "StrongTestPassword123!";
        let (alice_state, local_id, bob_id, non_summable_toml) =
            create_claimable_guarantor_voucher(dir_guard.path(), pw, false);

        let dto = create_guarantor_claim_bundle_impl(
            None,
            local_id,
            bob_id.clone(),
            "100".into(),
            non_summable_toml,
            None,
            Some(false),
            Some(pw.into()),
            &alice_state,
        )
        .await
        .unwrap();
        assert!(!dto.bundle_data.is_empty());
        assert_eq!(dto.guarantor_id, bob_id);
        assert_eq!(dto.claimed_amount, "100");

        let history = {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .load_history_from_disk(&mut s, Some(pw))
                .unwrap()
        };
        let claim_rec = history
            .iter()
            .find(|r| r.bundle_id == dto.bundle_id)
            .expect("claim history record must be persisted");
        assert_eq!(claim_rec.direction, "sent");
        assert_eq!(claim_rec.recipient_id, bob_id);
        assert!(
            claim_rec.summable_amounts.is_empty(),
            "S04-F10: non-summable standard claim must NOT populate summable_amounts: {:?}",
            claim_rec.summable_amounts
        );
        assert_eq!(claim_rec.countable_items.len(), 1);
        assert_eq!(
            claim_rec.countable_items.values().copied().next(),
            Some(1),
            "S04-F10: non-summable standard claim must count 1 claimed voucher, got: {:?}",
            claim_rec.countable_items
        );
    }

    #[tokio::test]
    async fn test_guarantor_claim_summable_standard_records_summable_amounts() {
        let dir_guard = TempDirGuard::new("s04_claim_summable");
        let pw = "StrongTestPassword123!";
        let (alice_state, local_id, bob_id, summable_toml) =
            create_claimable_guarantor_voucher(dir_guard.path(), pw, true);

        let dto = create_guarantor_claim_bundle_impl(
            None,
            local_id,
            bob_id.clone(),
            "100".into(),
            summable_toml,
            None,
            Some(false),
            Some(pw.into()),
            &alice_state,
        )
        .await
        .unwrap();
        assert!(!dto.bundle_data.is_empty());
        assert_eq!(dto.guarantor_id, bob_id);
        assert_eq!(dto.claimed_amount, "100");

        let history = {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .load_history_from_disk(&mut s, Some(pw))
                .unwrap()
        };
        let claim_rec = history
            .iter()
            .find(|r| r.bundle_id == dto.bundle_id)
            .expect("claim history record must be persisted");
        assert_eq!(claim_rec.direction, "sent");
        assert_eq!(claim_rec.recipient_id, bob_id);
        assert!(
            claim_rec.countable_items.is_empty(),
            "summable standard claim must NOT populate countable_items: {:?}",
            claim_rec.countable_items
        );
        assert_eq!(claim_rec.summable_amounts.len(), 1);
        assert_eq!(
            claim_rec
                .summable_amounts
                .values()
                .map(String::as_str)
                .next(),
            Some("100"),
            "summable standard claim must record exact claimed sum '100', got: {:?}",
            claim_rec.summable_amounts
        );
    }

    struct GuarantorOutageFixture {
        _dir: TempDirGuard,
        alice_state: AppState,
        change_id: String,
        bob_id: String,
        std_toml: String,
        online: std::sync::Arc<std::sync::atomic::AtomicBool>,
        srv: tokio::task::JoinHandle<()>,
    }

    async fn setup_guarantor_outage_claim_fixture(pw: &str) -> GuarantorOutageFixture {
        use ed25519_dalek::{Signer, SigningKey};
        use human_money_core::humoco_proto::{
            decode_hex_fixed, encode_quarter,
            manifest::{AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy},
            types::{LockReceipt, LockReceiptKind},
        };
        use human_money_core::services::l2_gateway;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir_guard = TempDirGuard::new("l2_claim_timeout_zero");
        let mut svc_alice =
            setup_test_app(&dir_guard.path().join("alice"), "Alice", ALICE_PHRASE, pw);
        let mut svc_bob = setup_test_app(&dir_guard.path().join("bob"), "Bob", BOB_PHRASE, pw);
        let alice_id = svc_alice
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let bob_id = svc_bob
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let std_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let (std_def, _) = VoucherStandardDefinition::from_toml(&std_toml).unwrap();
        let std_map = std::collections::HashMap::from([(
            std_def.immutable.identity.uuid.clone(),
            std_toml.clone(),
        )]);

        let retain_q = encode_quarter(2035, 4).unwrap();
        let sk1 = SigningKey::from_bytes(&[89u8; 32]);
        let sk1_srv = sk1.clone();
        let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p1 = l1.local_addr().unwrap().port();
        let online = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let online_srv = std::sync::Arc::clone(&online);
        let srv = tokio::spawn(async move {
            let mut seq = 0u64;
            while let Ok((mut stream, _)) = l1.accept().await {
                let mut buf = [0u8; 65_536];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    continue;
                }
                if !online_srv.load(std::sync::atomic::Ordering::SeqCst) {
                    let body = r#"{"error":"unavailable"}"#;
                    let http = format!(
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    stream.write_all(http.as_bytes()).await.unwrap();
                    continue;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                let req: human_money_core::models::layer2_api::SyncLockBatchRequest =
                    serde_json::from_str(body_str).unwrap();
                let mut receipts = Vec::with_capacity(req.entries.len());
                for h in &req.entries {
                    seq += 1;
                    let wire = decode_hex_fixed::<
                        { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                    >(h)
                    .unwrap();
                    let entry =
                        human_money_core::humoco_proto::causal::LockEntry::from_wire_bytes(&wire)
                            .unwrap();
                    let mut r = LockReceipt {
                        kind: LockReceiptKind::FirstWrite,
                        lock_pub: sk1_srv.verifying_key().to_bytes(),
                        bucket: req.bucket,
                        slot: entry.slot,
                        child_lock: entry.child_lock,
                        entry_hash: entry.entry_hash().unwrap(),
                        retain_until_quarter: retain_q,
                        manifest_revision: 1,
                        write_seq: seq,
                        bucket_head: [0x44; 32],
                        recipient_nonce: req.recipient_nonce,
                        sig: [0; 64],
                    };
                    r.sig = sk1_srv.sign(&r.digest()).to_bytes();
                    receipts.push(r);
                }
                let resp = serde_json::json!({
                    "status": "ok",
                    "bucket": hex::encode(req.bucket),
                    "retain_until_quarter": retain_q,
                    "receipts": receipts,
                    "conflict": null,
                })
                .to_string();
                let http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    resp.len(),
                    resp
                );
                stream.write_all(http.as_bytes()).await.unwrap();
            }
        });

        let anchor_nonce = [41u8; 32];
        let mig_pub = svc_alice
            .with_wallet_and_identity(|_, id| {
                l2_gateway::derive_anchor_mig_signing_key(id, &anchor_nonce)
                    .map(|k| k.verifying_key().to_bytes())
            })
            .unwrap()
            .unwrap();
        let manifest = AnchorManifest {
            revision: 1,
            threshold: 1,
            servers: vec![crate::sync_client::signed_server_entry_for_test(
                format!("http://127.0.0.1:{p1}/sync.php"),
                format!("http://127.0.0.1:{p1}/d"),
                &sk1,
                sk1.verifying_key().to_bytes(),
                NominatedBy::Creator,
            )],
            successors: vec![],
            authority: AnchorAuthority {
                creator_mig_pub: mig_pub,
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let aid = manifest.rev1_anchor_id().unwrap();
        let mut ticket = GenesisTicket {
            anchor_id: aid,
            retain_until_quarter: retain_q,
            issued_at: 1_760_000_000,
            lock_pub: sk1.verifying_key().to_bytes(),
            bound_root_slot: None,
            sig: [0; 64],
        };
        ticket.sig = sk1.sign(&ticket.digest()).to_bytes();
        let manifest_clone = manifest.clone();
        svc_alice
            .register_l2_anchor_template_with_nonce(
                manifest,
                vec![ticket],
                Some(&anchor_nonce),
                Some(pw),
            )
            .unwrap();

        let voucher = svc_alice
            .create_new_voucher(
                &std_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(alice_id.clone()),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "100".into(),
                        ..Default::default()
                    },
                    layer2_anchor: Some(aid),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let bob_sig_bundle = svc_bob
            .create_detached_signature_response_bundle(
                &voucher,
                "guarantor",
                None,
                None,
                human_money_core::ContainerConfig::TargetDid(
                    alice_id.clone(),
                    human_money_core::PrivacyMode::TrialDecryption,
                ),
                Some(pw),
            )
            .unwrap();
        svc_alice
            .process_and_attach_signature(&bob_sig_bundle, &std_map, None, Some(pw))
            .unwrap();
        let root_lid = Wallet::calculate_local_instance_id(&voucher, &alice_id).unwrap();

        let mut svc_charlie = setup_test_app(
            &dir_guard.path().join("charlie"),
            "Charlie",
            CHARLIE_PHRASE,
            pw,
        );
        let charlie_id = svc_charlie
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        svc_charlie
            .update_l2_anchor_manifest(manifest_clone, Some(pw))
            .unwrap();

        let alice_state = create_test_state(svc_alice);
        online.store(true, std::sync::atomic::Ordering::SeqCst);
        let to_charlie = crate::services::transfer_service::create_transfer_bundle_impl(
            None,
            charlie_id,
            vec![crate::models::FrontendSourceTransfer {
                local_instance_id: root_lid,
                amount_to_send: "100".into(),
            }],
            None,
            None,
            std_map.clone(),
            None,
            Some(false),
            None,
            Some(pw.into()),
            &alice_state,
        )
        .await
        .unwrap();
        let recv = svc_charlie
            .receive_bundle(&to_charlie.bundle_data, &std_map, None, Some(pw), false)
            .unwrap();
        let charlie_root_lid = recv.involved_vouchers.into_iter().next().unwrap();

        online.store(false, std::sync::atomic::Ordering::SeqCst);
        // Holds Charlie (non-creator holder) state so guarantor claim satisfies creator-claim guard.
        let holder_state = create_test_state(svc_charlie);
        {
            let mut s = holder_state.service.lock().unwrap();
            s.lock_session();
            assert!(!s.is_session_active());
        }
        let res1 = crate::services::transfer_service::create_transfer_bundle_impl(
            None,
            bob_id.clone(),
            vec![crate::models::FrontendSourceTransfer {
                local_instance_id: charlie_root_lid,
                amount_to_send: "30".into(),
            }],
            None,
            None,
            std_map,
            None,
            Some(false),
            None,
            Some(pw.into()),
            &holder_state,
        )
        .await
        .unwrap();
        assert_ne!(res1.l2_dispatch[0].status, "confirmed");
        let change_id = {
            let s = holder_state.service.lock().unwrap();
            let u = s.unresolved_l2_send_intents().unwrap();
            assert_eq!(u.len(), 1);
            u[0].created_change_local_id.clone().unwrap()
        };
        GuarantorOutageFixture {
            _dir: dir_guard,
            alice_state: holder_state,
            change_id,
            bob_id,
            std_toml,
            online,
            srv,
        }
    }

    #[tokio::test]
    async fn guarantor_claim_reconciles_blocking_parent_intent_on_demand_under_timeout_zero() {
        let pw = "StrongTestPassword123!";
        let f = setup_guarantor_outage_claim_fixture(pw).await;
        f.online.store(true, std::sync::atomic::Ordering::SeqCst);
        let dto = create_guarantor_claim_bundle_impl(
            None,
            f.change_id,
            f.bob_id,
            "70".into(),
            f.std_toml,
            None,
            Some(false),
            Some(pw.into()),
            &f.alice_state,
        )
        .await
        .expect(
            "guarantor claim under timeout == 0 must reconcile blocking parent intent on demand",
        );
        assert!(!dto.bundle_data.is_empty());
        f.srv.abort();
    }
}
