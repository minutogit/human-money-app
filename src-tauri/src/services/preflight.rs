use std::collections::{HashMap, HashSet};
use std::time::Duration;

use human_money_core::app_service::l2_intents::L2SendIntent;
use human_money_core::app_service::AppService;
use human_money_core::humoco_proto::{
    causal::LockEntry,
    crypto::DEFAULT_LOCK_POW_BASE_BITS,
    manifest::AnchorManifest,
    types::{LockPubKey, LockReceiptKind},
};
use rand::RngCore;

use crate::gateway_resolver::{summarize_intent_dispatch, IntentDispatchObservation};
use crate::l2_lifecycle::{is_server_key_revoked, record_equivocation_and_refresh_cache};
use crate::models::FrontendError;
use crate::services::common::ensure_restore_l2_reconciled;
use crate::state::AppState;

/// Unified pre-flight checks enforced across value-outflow, claim, swap, issuance, and endorsement paths.
pub struct ValueOutflowPreflight<'a> {
    pub require_restore_reconciled: bool,
    pub check_known_offender_dids: &'a [&'a str],
    pub check_blocking_intent_local_ids: &'a [&'a str],
    pub check_anchor_id_quorum_health: Option<[u8; 32]>,
    pub preverified_anchor_manifest: Option<&'a AnchorManifest>,
}

/// Generates a fresh 32-byte non-zero Sync Lock request nonce.
pub(crate) fn random_non_zero_nonce() -> [u8; 32] {
    let mut nonce = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    if nonce == [0u8; 32] {
        nonce[0] = 1;
    }
    nonce
}

/// Runs configured pre-flight safety checks synchronously under the locked `AppService`.
pub fn run_value_outflow_preflight(
    state: &AppState,
    service: &mut AppService,
    password: Option<&str>,
    req: &ValueOutflowPreflight<'_>,
) -> Result<(), FrontendError> {
    if req.require_restore_reconciled {
        ensure_restore_l2_reconciled(state, service, password)?;
    }

    if req.require_restore_reconciled
        || !req.check_known_offender_dids.is_empty()
        || !req.check_blocking_intent_local_ids.is_empty()
    {
        service
            .with_wallet(|wallet| -> Result<(), FrontendError> {
                wallet
                    .assert_not_known_offender(wallet.get_user_id())
                    .map_err(FrontendError::from)?;
                for did in req.check_known_offender_dids {
                    wallet
                        .assert_not_known_offender(did)
                        .map_err(FrontendError::from)?;
                }
                for local_id in req.check_blocking_intent_local_ids {
                    wallet
                        .assert_no_blocking_l2_intent(local_id)
                        .map_err(FrontendError::from)?;
                }
                Ok(())
            })
            .map_err(FrontendError::from)??;
    }

    if let Some(anchor_id) = req.check_anchor_id_quorum_health {
        let anchor_hex = hex::encode(anchor_id);
        let manifest = if let Some(preverified) = req.preverified_anchor_manifest {
            preverified.clone()
        } else {
            service
                .with_wallet(|w| w.profile.l2_anchor_manifests.get(&anchor_hex).cloned())
                .map_err(FrontendError::from)?
                .ok_or_else(|| {
                    FrontendError::with_code(
                        "error.l2.anchorManifestMissing",
                        format!("Anchor manifest not found for {anchor_hex}"),
                    )
                })?
        };
        manifest
            .verify_anchor_id(&anchor_id)
            .map_err(|e| FrontendError::from(format!("Invalid anchor manifest: {e}")))?;
        let committee = manifest
            .committee()
            .map_err(|e| FrontendError::from(format!("Invalid anchor committee: {e}")))?;

        let offenders = state.get_or_load_server_offender_list(service, password)?;
        let healthy_servers = manifest
            .servers
            .iter()
            .filter(|s| !is_server_key_revoked(&offenders, &s.lock_pub, Some(&s.admin_pub)))
            .count();
        let threshold = usize::from(committee.threshold);
        if healthy_servers < threshold {
            return Err(FrontendError::with_code(
                "error.l2.anchorQuorumUnhealthy",
                format!(
                    "Anchor quorum has only {healthy_servers}/{} non-banned servers (threshold {threshold})",
                    manifest.servers.len()
                ),
            ));
        }
    }

    Ok(())
}

/// Builds a full hop-0 catch-up `entries` list and verified heal QCs from `intent.entries`
/// (and optional wallet profile `l2_quorum_certificates`) when `intent.entries` already starts at
/// hop 0 and a lagging server returned HTTP `422` (`missing_parent`).
pub(crate) fn build_hop0_catchup_for_intent(
    intent: &L2SendIntent,
    pow_base_bits: u32,
    profile_qcs: Option<
        &std::collections::BTreeMap<
            String,
            Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
        >,
    >,
) -> Option<(
    Vec<String>,
    Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
)> {
    if intent.entries.first().map(|e| e.depth) != Some(0) {
        return None;
    }
    let mut entries = intent.entries.clone();
    if pow_base_bits > 0 {
        for entry in &mut entries {
            let req_bits = human_money_core::humoco_proto::crypto::required_lock_pow_bits(
                pow_base_bits,
                entry.depth,
            );
            if !human_money_core::humoco_proto::crypto::verify_lock_pow(
                &entry.slot,
                &entry.child_lock,
                entry.depth,
                entry.pow_nonce,
                req_bits,
            ) {
                entry.pow_nonce = human_money_core::humoco_proto::crypto::solve_lock_pow(
                    &entry.slot,
                    &entry.child_lock,
                    entry.depth,
                    req_bits,
                    entry.pow_nonce,
                    1u64 << 24,
                )?;
            }
        }
    }
    let mut entries_hex = Vec::with_capacity(entries.len());
    for entry in entries {
        let wire = entry.to_wire_bytes().ok()?;
        entries_hex.push(hex::encode(wire));
    }
    let empty_qcs = std::collections::BTreeMap::new();
    let qcs = human_money_core::services::l2_gateway::collect_verified_intent_heal_qcs(
        intent,
        profile_qcs.unwrap_or(&empty_qcs),
    );
    Some((entries_hex, qcs))
}

/// Lazily loads profile `l2_quorum_certificates` from the unlocked wallet session (if still
/// active) and builds a hop-0 catch-up payload for `intent`.
pub(crate) fn build_hop0_catchup_from_session(
    state: &AppState,
    session: &crate::session::SessionToken,
    intent: &L2SendIntent,
    pow_base_bits: u32,
) -> Option<(
    Vec<String>,
    Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
)> {
    if intent.entries.first().map(|e| e.depth) != Some(0) {
        return None;
    }
    state
        .with_session(session, |service| {
            service
                .with_wallet(|w| {
                    build_hop0_catchup_for_intent(
                        intent,
                        pow_base_bits,
                        Some(&w.profile.l2_quorum_certificates),
                    )
                })
                .map_err(FrontendError::from)
        })
        .ok()
        .flatten()
        .flatten()
        .or_else(|| build_hop0_catchup_for_intent(intent, pow_base_bits, None))
}

/// Checks whether a dispatch observed `507 bucket_entry_limit_reached` or series anchor usage,
/// updating sealed `STORE_L2_LIFECYCLE` rollover tracking accordingly.
pub(crate) fn record_series_dispatch_feedback(
    service: &mut human_money_core::app_service::AppService,
    intent: &L2SendIntent,
    dispatch: &crate::gateway_resolver::CommitteeDispatchResult,
    password: Option<&str>,
) {
    let anchor_hex = hex::encode(intent.anchor_id);
    let hit_limit = dispatch
        .rejected_errors
        .iter()
        .any(|(_, status, err)| *status == 507 && err == "bucket_entry_limit_reached");
    if hit_limit {
        crate::l2_lifecycle::mark_series_anchor_full(service, &anchor_hex, password);
    }
}

/// Dispatches staged durable `L2SendIntent`s to their committee servers, handles `409 epoch_frozen`
/// manifest upgrades and `410 revoked` relocations via the shared upgrade path, verifies competing
/// entries resiliently, persists server equivocation proofs with delegation cache lookups, and
/// returns honest dispatch observations.
pub async fn dispatch_l2_send_intents(
    state: &AppState,
    session: &crate::session::SessionToken,
    intents: &[L2SendIntent],
    pow_base_bits: u32,
    password: Option<&str>,
) -> Result<Vec<IntentDispatchObservation>, FrontendError> {
    if intents.is_empty() {
        return Ok(Vec::new());
    }

    let client = crate::sync_client::create_sync_http_client();
    let now_ms = u64::try_from(chrono::Utc::now().timestamp_millis())
        .map_err(|_| FrontendError::from("Invalid verification time".to_string()))?;
    let now_secs = now_ms / 1000;
    let mut l2_dispatch = Vec::with_capacity(intents.len());

    for intent in intents {
        let local_id = &intent.local_instance_id;
        let (mut active_nonce, reqs_res, mut lifecycle, creator_id, guarantor_dids) = state
            .with_session_required(
                session,
                "Wallet session changed during L2 dispatch",
                |service| {
                    let nonce = random_non_zero_nonce();
                    let known_heads = crate::state::load_known_head_receipts_for_anchor(
                        service,
                        &intent.anchor_id,
                        password,
                    )?;
                    let lifecycle = match state.get_or_load_internal_lifecycle(service, password) {
                        Ok(lc) => lc,
                        Err(err) => {
                            log::warn!(
                                "Failed to load internal lifecycle probe cache before L2 intent dispatch ({}): {}",
                                local_id,
                                err
                            );
                            Default::default()
                        }
                    };
                    let reqs_res = service
                        .build_intent_committee_request_chunks(
                            local_id,
                            &nonce,
                            &known_heads,
                            true,
                            pow_base_bits,
                        )
                        .map_err(FrontendError::from);
                    let (creator_id, guarantor_dids) = service
                        .with_wallet(|w| {
                            w.get_voucher_instance(local_id)
                                .map(|inst| {
                                    let creator = inst.voucher.creator_profile.id.clone();
                                    let guarantors = inst
                                        .voucher
                                        .signatures
                                        .iter()
                                        .filter(|s| s.role.eq_ignore_ascii_case("guarantor"))
                                        .map(|s| s.signer_id.clone())
                                        .collect::<Vec<_>>();
                                    (creator, guarantors)
                                })
                                .unwrap_or((None, Vec::new()))
                        })
                        .map_err(FrontendError::from)?;
                    Ok((nonce, reqs_res, lifecycle, creator_id, guarantor_dids))
                },
            )?;

        let request_chunks = match reqs_res {
            Ok(reqs) => reqs,
            Err(err) => {
                log::warn!(
                    "Failed to build L2 intent committee requests for {}: {}",
                    local_id,
                    err.message
                );
                l2_dispatch.push(IntentDispatchObservation {
                    local_instance_id: local_id.clone(),
                    status: "pending".into(),
                    http_status: None,
                });
                continue;
            }
        };

        let mut dispatch = crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
            &client,
            &request_chunks,
            Duration::from_secs(4),
            &lifecycle.l2_probe_cache,
        )
        .await;
        if let Some(wave0) = request_chunks.first() {
            crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                &client,
                Duration::from_secs(4),
                &lifecycle.l2_probe_cache,
                wave0,
                &mut dispatch,
                || build_hop0_catchup_from_session(state, session, intent, pow_base_bits),
            )
            .await;
        }
        let mut all_competing_entries = dispatch.competing_entries.clone();
        let mut all_receipts_for_equiv = dispatch.receipts.clone();
        let mut all_equiv_proofs = dispatch.equivocation_proofs.clone();

        // Handle `409 epoch_frozen` manifest upgrades and `410 revoked` relocations via shared path.
        let upgrade = crate::checkout::resolve_manifest_upgrade_after_dispatch(
            state,
            session,
            &client,
            &intent.anchor_id,
            creator_id.as_deref(),
            &guarantor_dids,
            &lifecycle,
            &intent.manifest,
            &dispatch,
            password,
        )
        .await?;

        if upgrade.upgraded_manifest.is_some() || upgrade.relocated {
            if let Some((newer_manifest, upgraded_pow_bits)) = upgrade.upgraded_manifest {
                let upgrade_pow_bits = pow_base_bits.max(upgraded_pow_bits);
                let next_nonce = random_non_zero_nonce();
                let (fresh_lc, next_chunks_opt) = state.with_session_required(
                    session,
                    "Wallet session changed during L2 manifest upgrade retry",
                    |service| {
                        let updated_reqs = match service
                            .update_l2_anchor_manifest(newer_manifest.clone(), password)
                        {
                            Ok(_) => {
                                let known_heads =
                                    crate::state::load_known_head_receipts_for_anchor(
                                        service,
                                        &intent.anchor_id,
                                        password,
                                    )?;
                                match service.build_intent_committee_request_chunks(
                                    local_id,
                                    &next_nonce,
                                    &known_heads,
                                    true,
                                    upgrade_pow_bits,
                                ) {
                                    Ok(reqs) => Some(reqs),
                                    Err(err) => {
                                        log::warn!(
                                            "Rebuilding L2 intent requests after manifest upgrade failed for {}: {}",
                                            local_id,
                                            err
                                        );
                                        None
                                    }
                                }
                            }
                            Err(err) => {
                                log::warn!(
                                    "Persisting upgraded L2 anchor manifest failed for {}: {}",
                                    local_id,
                                    err
                                );
                                None
                            }
                        };
                        let fresh_lc = state
                            .get_or_load_internal_lifecycle(service, password)
                            .map_err(FrontendError::from)?;
                        Ok((fresh_lc, updated_reqs))
                    },
                )?;
                lifecycle = fresh_lc;
                if let Some(next_chunks) = next_chunks_opt {
                    active_nonce = next_nonce;
                    if !next_chunks.is_empty() {
                        let mut dispatch2 =
                            crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                                &client,
                                &next_chunks,
                                Duration::from_secs(4),
                                &lifecycle.l2_probe_cache,
                            )
                            .await;
                        if let Some(wave0) = next_chunks.first() {
                            crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                                &client,
                                Duration::from_secs(4),
                                &lifecycle.l2_probe_cache,
                                wave0,
                                &mut dispatch2,
                                || {
                                    build_hop0_catchup_from_session(
                                        state,
                                        session,
                                        intent,
                                        upgrade_pow_bits,
                                    )
                                },
                            )
                            .await;
                        }
                        all_competing_entries.extend(dispatch2.competing_entries.iter().cloned());
                        all_receipts_for_equiv.extend(dispatch2.receipts.iter().cloned());
                        all_equiv_proofs.extend(dispatch2.equivocation_proofs.iter().cloned());
                        dispatch = dispatch2;
                    } else {
                        dispatch = crate::gateway_resolver::CommitteeDispatchResult::default();
                    }
                }
            } else {
                lifecycle = state.with_session_required(
                    session,
                    "Wallet session changed during L2 relocation retry",
                    |service| {
                        state
                            .get_or_load_internal_lifecycle(service, password)
                            .map_err(FrontendError::from)
                    },
                )?;
                let pending_retry_pubs: HashSet<LockPubKey> = dispatch
                    .pending_retries
                    .iter()
                    .map(|(s, _)| s.lock_pub)
                    .collect();
                let mut retried_pubs: HashSet<LockPubKey> = upgrade.relocated_lock_pubs.clone();
                retried_pubs.extend(pending_retry_pubs);
                let retry_chunks: Vec<Vec<_>> = request_chunks
                    .iter()
                    .map(|wave| {
                        wave.iter()
                            .filter(|(s, _)| retried_pubs.contains(&s.lock_pub))
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .filter(|wave| !wave.is_empty())
                    .collect();
                if !retry_chunks.is_empty() {
                    let mut dispatch2 =
                        crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                            &client,
                            &retry_chunks,
                            Duration::from_secs(4),
                            &lifecycle.l2_probe_cache,
                        )
                        .await;
                    if let Some(wave0) = retry_chunks.first() {
                        crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                            &client,
                            Duration::from_secs(4),
                            &lifecycle.l2_probe_cache,
                            wave0,
                            &mut dispatch2,
                            || {
                                build_hop0_catchup_from_session(
                                    state,
                                    session,
                                    intent,
                                    pow_base_bits,
                                )
                            },
                        )
                        .await;
                    }
                    all_competing_entries.extend(dispatch2.competing_entries.iter().cloned());
                    all_receipts_for_equiv.extend(dispatch2.receipts.iter().cloned());
                    all_equiv_proofs.extend(dispatch2.equivocation_proofs.iter().cloned());
                    crate::checkout::merge_receipts_dedup(
                        &mut dispatch.receipts,
                        dispatch2.receipts,
                    );
                    crate::gateway_resolver::replace_retried_pending_retries(
                        &mut dispatch,
                        &retried_pubs,
                        dispatch2.pending_retries,
                    );
                }
            }
        }

        let (receipts_recorded_ok, has_verified_ok, has_verified_conflict) = if !dispatch
            .receipts
            .is_empty()
            || !all_competing_entries.is_empty()
            || !all_receipts_for_equiv.is_empty()
            || !all_equiv_proofs.is_empty()
            || dispatch
                .rejected_errors
                .iter()
                .any(|(_, s, e)| *s == 507 && e == "bucket_entry_limit_reached")
        {
            state.with_session_required(
                session,
                "Wallet session changed before L2 intent receipts could be persisted",
                |service| {
                    record_series_dispatch_feedback(service, intent, &dispatch, password);
                    crate::state::record_known_head_receipts(
                        service,
                        &intent.anchor_id,
                        &all_receipts_for_equiv,
                        password,
                    )?;

                    if let Some(proof) =
                        human_money_core::services::l2_gateway::detect_equivocation(
                            &all_receipts_for_equiv,
                        )
                    {
                        all_equiv_proofs.push(proof);
                    }
                    for proof in &all_equiv_proofs {
                        if let Err(err) = record_equivocation_and_refresh_cache(
                            state,
                            service,
                            &lifecycle.l2_probe_cache,
                            proof,
                            now_secs.max(1),
                            password,
                        ) {
                            log::warn!(
                                "Failed to persist server equivocation proof: {}",
                                err.message
                            );
                        }
                    }

                    let offenders = state.get_or_load_server_offender_list(service, password)?;
                    let current_intent = match service.pending_l2_send_intent(local_id) {
                        Ok(ci) => ci,
                        Err(err) => {
                            log::warn!(
                                "Pending L2 send intent {} missing when recording receipts: {}",
                                local_id,
                                err
                            );
                            return Ok((false, false, false));
                        }
                    };

                    let valid_slots: HashSet<[u8; 32]> =
                        current_intent.entries.iter().map(|e| e.slot).collect();
                    let voucher_opt = service
                        .with_wallet(|w| {
                            let mut v_opt = current_intent
                                .created_change_local_id
                                .as_deref()
                                .and_then(|cid| w.get_voucher_instance(cid))
                                .or_else(|| w.get_voucher_instance(local_id))
                                .map(|i| i.voucher.clone());
                            if let (Some(ref mut v), Ok(intent_tx)) = (
                                &mut v_opt,
                                serde_json::from_slice::<
                                    human_money_core::models::voucher::Transaction,
                                >(
                                    &current_intent.transaction_bytes
                                ),
                            ) {
                                if !v.transactions.iter().any(|t| t.t_id == intent_tx.t_id) {
                                    v.transactions.push(intent_tx);
                                }
                            }
                            v_opt
                        })
                        .map_err(FrontendError::from)?;

                    type CompetingEntryKey = ([u8; 32], [u8; 32], [u8; 32]);
                    let mut verified_competing_by_key: HashMap<CompetingEntryKey, LockEntry> =
                        HashMap::new();
                    if let Some(ref voucher) = voucher_opt {
                        for ce in all_competing_entries
                            .iter()
                            .filter(|ce| valid_slots.contains(&ce.slot))
                        {
                            let Ok(ce_hash) = ce.entry_hash() else {
                                continue;
                            };
                            let valid = voucher.transactions.iter().rev().any(|hop_tx| {
                                let Ok(ds_tag) =
                                    human_money_core::services::l2_gateway::derive_challenge_tag_bytes(
                                        hop_tx,
                                    )
                                else {
                                    return false;
                                };
                                if human_money_core::humoco_proto::derive_slot(
                                    &intent.anchor_id,
                                    &ds_tag,
                                ) != ce.slot
                                {
                                    return false;
                                }
                                let Ok(local_t_id) =
                                    human_money_core::crypto::decode_bs58_fixed::<32>(
                                        &hop_tx.t_id,
                                        "hop.t_id",
                                    )
                                else {
                                    return false;
                                };
                                if ce.child_lock == local_t_id {
                                    return false;
                                }
                                human_money_core::services::l2_gateway::verify_competing_entry_and_build_fingerprint(
                                    &intent.anchor_id,
                                    &ds_tag,
                                    ce,
                                    voucher,
                                    Some(&current_intent.manifest.authority.creator_mig_pub),
                                    DEFAULT_LOCK_POW_BASE_BITS,
                                )
                                .is_ok()
                            });
                            if valid {
                                verified_competing_by_key
                                    .entry((ce.slot, ce.child_lock, ce_hash))
                                    .or_insert_with(|| ce.clone());
                            }
                        }
                    }

                    let Ok(committee) = current_intent.manifest.committee() else {
                        return Ok((false, false, false));
                    };
                    let admin_by_lock: HashMap<LockPubKey, [u8; 32]> = current_intent
                        .manifest
                        .servers
                        .iter()
                        .map(|s| (s.lock_pub, s.admin_pub))
                        .collect();

                    let mut filtered_receipts = Vec::new();
                    let mut chosen_competing: Option<LockEntry> = None;
                    for r in &dispatch.receipts {
                        let Some(matched_entry) =
                            current_intent.entries.iter().find(|e| e.slot == r.slot)
                        else {
                            continue;
                        };
                        let Ok(matched_entry_hash) = matched_entry.entry_hash() else {
                            continue;
                        };
                        if !committee.contains(&r.lock_pub)
                            || is_server_key_revoked(
                                &offenders,
                                &r.lock_pub,
                                admin_by_lock.get(&r.lock_pub),
                            )
                            || r.bucket
                                != human_money_core::humoco_proto::derive_bucket(
                                    &intent.anchor_id,
                                    &r.lock_pub,
                                )
                            || r.recipient_nonce != active_nonce
                            || r.write_seq == 0
                            || r.retain_until_quarter
                                != current_intent.manifest.retain_until_quarter
                            || !r.verify_signature()
                        {
                            continue;
                        }
                        let is_conflict = r.kind == LockReceiptKind::ConflictSeen
                            || r.child_lock != matched_entry.child_lock
                            || (r.kind == LockReceiptKind::FirstWrite
                                && r.entry_hash != matched_entry_hash);
                        if is_conflict {
                            let Some(verified_ce) =
                                verified_competing_by_key.get(&(r.slot, r.child_lock, r.entry_hash))
                            else {
                                continue;
                            };
                            if chosen_competing.is_none() {
                                chosen_competing = Some(verified_ce.clone());
                            }
                        }
                        filtered_receipts.push(r.clone());
                    }

                    if filtered_receipts.is_empty() {
                        let nothing_expected =
                            dispatch.receipts.is_empty() && all_competing_entries.is_empty();
                        return Ok((nothing_expected, false, false));
                    }

                    let verified_conflict = chosen_competing.is_some();
                    match service.record_intent_server_receipts(
                        local_id,
                        &active_nonce,
                        &filtered_receipts,
                        chosen_competing.as_ref(),
                        pow_base_bits,
                        now_ms,
                        password,
                    ) {
                        Ok((terminal_opt, equiv_opt)) => {
                            if matches!(
                                terminal_opt,
                                Some(human_money_core::models::l2_intent::IntentTerminalResolution::Confirmed { .. })
                            ) && current_intent.manifest.authority.cosigner_mig_pubs.is_empty()
                            {
                                crate::l2_lifecycle::record_series_anchor_usage(
                                    service,
                                    &hex::encode(current_intent.anchor_id),
                                    u32::try_from(current_intent.entries.len().max(1)).unwrap_or(1),
                                    password,
                                );
                            }
                            if let Some(equiv_proof) = equiv_opt {
                                if let Err(err) = record_equivocation_and_refresh_cache(
                                    state,
                                    service,
                                    &lifecycle.l2_probe_cache,
                                    &equiv_proof,
                                    now_secs.max(1),
                                    password,
                                ) {
                                    log::warn!(
                                        "Failed to persist server equivocation proof: {}",
                                        err.message
                                    );
                                }
                            }
                            Ok((true, true, verified_conflict))
                        }
                        Err(err) => {
                            log::warn!("Recording L2 send intent receipts failed: {}", err);
                            Ok((false, false, false))
                        }
                    }
                },
            )?
        } else {
            (true, false, false)
        };

        let mut obs = summarize_intent_dispatch(local_id, &dispatch);
        if !receipts_recorded_ok {
            obs.status = "pending".to_string();
        } else if has_verified_conflict {
            obs.status = "conflict".to_string();
        } else if obs.status == "conflict" {
            obs.status = if has_verified_ok {
                "confirmed".to_string()
            } else {
                "pending".to_string()
            };
        }
        l2_dispatch.push(obs);
    }

    Ok(l2_dispatch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::fs_helpers::TempDirGuard;
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::{
        humoco_proto::{
            crypto::DEFAULT_LOCK_POW_BASE_BITS,
            encode_quarter,
            manifest::{AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy, ServerEntry},
        },
        models::{
            conflict::{ConflictRole, ProofOfDoubleSpend, ProofStoreEntry},
            profile::PublicProfile,
            voucher::ValueDefinition,
        },
        services::l2_gateway,
        test_utils::{self, ACTORS},
        NewVoucherData,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn make_creator_server_entry(addr: std::net::SocketAddr, sk: &SigningKey) -> ServerEntry {
        crate::sync_client::signed_server_entry_for_test(
            format!("http://{addr}/sync.php"),
            format!("http://{addr}/d"),
            sk,
            sk.verifying_key().to_bytes(),
            NominatedBy::Creator,
        )
    }

    fn register_anchored_voucher(
        service: &mut AppService,
        addr: std::net::SocketAddr,
        sk: &SigningKey,
        anchor_nonce: &[u8; 32],
        pw: &str,
    ) -> (AnchorManifest, [u8; 32], String, SigningKey) {
        let mig_sk = service
            .with_wallet_and_identity(|_, id| {
                l2_gateway::derive_anchor_mig_signing_key(id, anchor_nonce)
            })
            .unwrap()
            .unwrap();
        let retain_q = encode_quarter(2035, 4).unwrap();
        let manifest = AnchorManifest {
            revision: 1,
            threshold: 1,
            servers: vec![make_creator_server_entry(addr, sk)],
            successors: vec![],
            authority: AnchorAuthority {
                creator_mig_pub: mig_sk.verifying_key().to_bytes(),
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let anchor_id = manifest.rev1_anchor_id().unwrap();
        let mut ticket = GenesisTicket {
            anchor_id,
            retain_until_quarter: retain_q,
            issued_at: 1_760_000_000,
            lock_pub: sk.verifying_key().to_bytes(),
            sig: [0u8; 64],
            bound_root_slot: None,
        };
        ticket.sig = sk.sign(&ticket.digest()).to_bytes();
        service
            .register_l2_anchor_template_with_nonce(
                manifest.clone(),
                vec![ticket],
                Some(anchor_nonce),
                Some(pw),
            )
            .unwrap();

        let user_id = service
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let std_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        service
            .create_new_voucher(
                &std_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(user_id),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "50".into(),
                        ..Default::default()
                    },
                    layer2_anchor: Some(anchor_id),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let local_id = service
            .with_wallet_and_identity(|w, id| w.list_vouchers(Some(id), None, None, None))
            .unwrap()[0]
            .local_instance_id
            .clone();
        (manifest, anchor_id, local_id, mig_sk)
    }

    fn build_migrated_rev2_manifest(
        manifest_rev1: &AnchorManifest,
        anchor_id: [u8; 32],
        sk1: &SigningKey,
        sk2: &SigningKey,
        creator_mig_sk: &SigningKey,
        addr2: std::net::SocketAddr,
    ) -> AnchorManifest {
        let retain_q = manifest_rev1.retain_until_quarter;
        let prop = human_money_core::services::l2_rotation::build_creator_rotation_proposal(
            anchor_id,
            manifest_rev1,
            1,
            vec![make_creator_server_entry(addr2, sk2)],
            Vec::new(),
            1_760_000_050,
            creator_mig_sk,
        )
        .unwrap();
        let state_hash = human_money_core::humoco_proto::compute_import_union_state_hash(
            &anchor_id,
            2,
            None,
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        let prop_hash = prop.core_digest().unwrap();
        let mut ack2 = human_money_core::humoco_proto::ImportAck {
            anchor_id,
            proposal_hash: prop_hash,
            to_rev: 2,
            imported_state_hash: state_hash,
            retain_until_quarter: retain_q,
            lock_pub: sk2.verifying_key().to_bytes(),
            acked_at: 1_760_000_050,
            sig: [0u8; 64],
        };
        ack2.sig = sk2.sign(&ack2.digest()).to_bytes();
        let commit_d = human_money_core::humoco_proto::MigrationCert::commit_digest(
            &anchor_id,
            &prop_hash,
            2,
            &state_hash,
        );
        let commit_sig = human_money_core::humoco_proto::CommitteeSignature {
            lock_pub: sk1.verifying_key().to_bytes(),
            committed_at: 1_760_000_050,
            sig: sk1.sign(&commit_d).to_bytes(),
        };
        let (manifest_rev2, _) =
            human_money_core::services::l2_rotation::assemble_migrated_manifest(
                manifest_rev1,
                &anchor_id,
                prop,
                state_hash,
                vec![ack2],
                vec![commit_sig],
            )
            .unwrap();
        manifest_rev2
    }

    fn spawn_single_http_response(
        listener: tokio::net::TcpListener,
        hits: Arc<AtomicUsize>,
        status_line: &'static str,
        body: String,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                hits.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 16384];
                let read_n = sock.read(&mut buf).await.unwrap();
                assert!(read_n > 0);
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        })
    }

    #[tokio::test]
    async fn k2_corrupt_known_heads_blocks_intent_dispatch_without_http() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir(
            "k2_corrupt_sidecar_preflight",
        ));
        let pw = "test-pw";
        let (mut service, _) =
            test_utils::setup_service_with_profile(&dir_guard.0, &ACTORS.alice, "Alice", pw);
        service.unlock_session(pw, 600).unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&hits);
        let server_task = tokio::spawn(async move {
            while let Ok((_sock, _)) = listener.accept().await {
                hits_bg.fetch_add(1, Ordering::SeqCst);
            }
        });

        let sk1 = SigningKey::from_bytes(&[73u8; 32]);
        let (_manifest, _anchor_id, local_id, _mig_sk) =
            register_anchored_voucher(&mut service, addr, &sk1, &[42u8; 32], pw);
        service
            .prepare_l2_send_intent(&local_id, DEFAULT_LOCK_POW_BASE_BITS, Some(pw))
            .unwrap();
        let intent = service.pending_l2_send_intent(&local_id).unwrap();

        service
            .save_blob(
                crate::state::StorageTier::DeviceState,
                crate::state::STORE_KNOWN_LOCK_HEADS.key,
                b"{corrupt-lock-heads",
                Some(pw),
            )
            .unwrap();

        let state = crate::test_support::create_test_state(service);
        let session = {
            let s = state.lock_service().unwrap();
            state.session_token_for_service(&s).unwrap()
        };
        let err = dispatch_l2_send_intents(
            &state,
            &session,
            &[intent],
            DEFAULT_LOCK_POW_BASE_BITS,
            Some(pw),
        )
        .await
        .expect_err("Corrupt anti-rollback sidecar must fail closed before sending L2 requests");

        server_task.abort();
        assert!(
            err.message.contains("Failed to parse")
                && err
                    .message
                    .contains(crate::state::STORE_KNOWN_LOCK_HEADS.key),
            "unexpected corrupt known_heads error: {:?}",
            err
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "Zero HTTP requests may be dispatched when known heads fail to load"
        );
    }

    #[tokio::test]
    async fn s06_f4_f9_dispatch_intent_upgrades_on_409_and_demotes_rejected_receipts_to_pending() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("s06_f4_f9_dispatch"));
        let pw = "pw-s06-f4";
        let (mut service, _) =
            test_utils::setup_service_with_profile(&dir_guard.0, &ACTORS.alice, "Alice", pw);
        service.unlock_session(pw, 600).unwrap();

        let sk1 = SigningKey::from_bytes(&[91u8; 32]);
        let sk2 = SigningKey::from_bytes(&[92u8; 32]);
        let listener1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr1 = listener1.local_addr().unwrap();
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();

        let (manifest_rev1, anchor_id, local_id, creator_mig_sk) =
            register_anchored_voucher(&mut service, addr1, &sk1, &[55u8; 32], pw);
        let anchor_hex = hex::encode(anchor_id);
        let retain_q = manifest_rev1.retain_until_quarter;
        let manifest_rev2 = build_migrated_rev2_manifest(
            &manifest_rev1,
            anchor_id,
            &sk1,
            &sk2,
            &creator_mig_sk,
            addr2,
        );

        let s1_hits = Arc::new(AtomicUsize::new(0));
        let s1_body = serde_json::json!({
            "error": "epoch_frozen",
            "latest_manifest": manifest_rev2,
        })
        .to_string();
        let s1_task =
            spawn_single_http_response(listener1, Arc::clone(&s1_hits), "409 Conflict", s1_body);

        let sk2_pub = sk2.verifying_key().to_bytes();
        let bad_receipt = human_money_core::humoco_proto::types::LockReceipt {
            kind: human_money_core::humoco_proto::types::LockReceiptKind::FirstWrite,
            lock_pub: sk2_pub,
            bucket: human_money_core::humoco_proto::derive_bucket(&anchor_id, &sk2_pub),
            slot: [1u8; 32],
            child_lock: [2u8; 32],
            entry_hash: [3u8; 32],
            recipient_nonce: [4u8; 32],
            write_seq: 0,
            bucket_head: [0u8; 32],
            retain_until_quarter: retain_q,
            manifest_revision: 1,
            sig: [0u8; 64],
        };
        let s2_hits = Arc::new(AtomicUsize::new(0));
        let s2_body = serde_json::json!({
            "results": [{ "status": "ok", "receipt": bad_receipt }]
        })
        .to_string();
        let s2_task =
            spawn_single_http_response(listener2, Arc::clone(&s2_hits), "200 OK", s2_body);

        service
            .prepare_l2_send_intent(&local_id, DEFAULT_LOCK_POW_BASE_BITS, Some(pw))
            .unwrap();
        let intent = service.pending_l2_send_intent(&local_id).unwrap();

        let state = crate::test_support::create_test_state(service);
        let session = {
            let s = state.lock_service().unwrap();
            state.session_token_for_service(&s).unwrap()
        };
        let obs = dispatch_l2_send_intents(
            &state,
            &session,
            &[intent],
            DEFAULT_LOCK_POW_BASE_BITS,
            Some(pw),
        )
        .await
        .unwrap();

        s1_task.abort();
        s2_task.abort();

        assert_eq!(s1_hits.load(Ordering::SeqCst), 1);
        assert_eq!(
            s2_hits.load(Ordering::SeqCst),
            1,
            "S06-F4: 409 epoch_frozen must upgrade manifest to rev=2 and retry against Server 2"
        );
        let stored_rev = state
            .lock_service()
            .unwrap()
            .with_wallet(|w| {
                w.profile
                    .l2_anchor_manifests
                    .get(&anchor_hex)
                    .map(|m| m.revision)
            })
            .unwrap();
        assert_eq!(stored_rev, Some(2));
        assert_eq!(
            obs[0].status, "pending",
            "S06-F9: rejected/unrecorded 200 OK receipts must NOT report confirmed (got {:?})",
            obs[0]
        );
    }

    fn make_three_server_manifest(
        s1_sk: &SigningKey,
        s2_sk: &SigningKey,
        s3_sk: &SigningKey,
        threshold: u8,
    ) -> AnchorManifest {
        let mk = |n: u8, sk: &SigningKey| {
            crate::sync_client::signed_server_entry_for_test(
                format!("https://s{n}.example/sync.php"),
                format!("https://s{n}.example/d"),
                sk,
                sk.verifying_key().to_bytes(),
                NominatedBy::Creator,
            )
        };
        AnchorManifest {
            revision: 1,
            threshold,
            servers: vec![mk(1, s1_sk), mk(2, s2_sk), mk(3, s3_sk)],
            successors: vec![],
            authority: AnchorAuthority {
                creator_mig_pub: SigningKey::from_bytes(&[41u8; 32])
                    .verifying_key()
                    .to_bytes(),
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: encode_quarter(2035, 4).unwrap(),
        }
    }

    #[test]
    fn test_run_value_outflow_preflight_blocks_restore_offender_and_intent() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("preflight_gates_part1"));
        let pw = "pw-preflight-gates";
        let state = crate::test_support::create_test_state(crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        ));
        let mut s = state.lock_service().unwrap();
        let s1_sk = SigningKey::from_bytes(&[31u8; 32]);
        let dummy_addr: std::net::SocketAddr = ([127, 0, 0, 1], 18080).into();
        let (_manifest, anchor_id, local_id, _mig_sk) =
            register_anchored_voucher(&mut s, dummy_addr, &s1_sk, &[41u8; 32], pw);
        let alice_did = s.with_wallet(|w| w.get_user_id().to_string()).unwrap();

        let bob_did = ACTORS.bob.user_id.as_str();
        run_value_outflow_preflight(
            &state,
            &mut s,
            Some(pw),
            &ValueOutflowPreflight {
                require_restore_reconciled: true,
                check_known_offender_dids: &[bob_did],
                check_blocking_intent_local_ids: &[local_id.as_str()],
                check_anchor_id_quorum_health: Some(anchor_id),
                preverified_anchor_manifest: None,
            },
        )
        .unwrap();

        state
            .mutate_internal_lifecycle(&mut s, Some(pw), |lc| {
                lc.pending_restore_l2_reconciliation = true;
            })
            .unwrap();
        let restore_err = run_value_outflow_preflight(
            &state,
            &mut s,
            Some(pw),
            &ValueOutflowPreflight {
                require_restore_reconciled: true,
                check_known_offender_dids: &[],
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: None,
                preverified_anchor_manifest: None,
            },
        )
        .expect_err("Restore lock must block preflight");
        assert!(restore_err.message.contains("Online-Sicherheitsabgleich"));
        state
            .mutate_internal_lifecycle(&mut s, Some(pw), |lc| {
                lc.pending_restore_l2_reconciliation = false;
            })
            .unwrap();

        s.get_unlocked_mut_for_test().0.proof_store.proofs.insert(
            "proof-h5-pre".to_string(),
            ProofStoreEntry {
                proof: ProofOfDoubleSpend {
                    proof_id: "proof-h5-pre".to_string(),
                    offender_id: bob_did.to_string(),
                    fork_point_prev_hash: "00".repeat(32),
                    ds_tag: "11".repeat(32),
                    conflicting_transactions: Vec::new(),
                    fingerprints: Vec::new(),
                    relay_evidence: None,
                    deletable_at: "2099-01-01T00:00:00Z".to_string(),
                    reporter_id: alice_did,
                    report_timestamp: "2026-01-01T00:00:00Z".to_string(),
                    reporter_signature: "sig".to_string(),
                    affected_voucher_name: None,
                    voucher_standard_uuid: None,
                    resolutions: None,
                    non_redeemable_test_voucher: false,
                },
                local_override: false,
                local_note: None,
                conflict_role: ConflictRole::default(),
            },
        );
        let offender_err = run_value_outflow_preflight(
            &state,
            &mut s,
            Some(pw),
            &ValueOutflowPreflight {
                require_restore_reconciled: false,
                check_known_offender_dids: &[bob_did],
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: None,
                preverified_anchor_manifest: None,
            },
        )
        .expect_err("KnownOffender counterparty must block preflight");
        assert!(
            offender_err.message.contains(bob_did) && offender_err.message.contains("proof-h5-pre")
        );
        s.get_unlocked_mut_for_test()
            .0
            .proof_store
            .proofs
            .remove("proof-h5-pre");

        s.prepare_l2_send_intent(&local_id, DEFAULT_LOCK_POW_BASE_BITS, Some(pw))
            .unwrap();
        let intent_err = run_value_outflow_preflight(
            &state,
            &mut s,
            Some(pw),
            &ValueOutflowPreflight {
                require_restore_reconciled: false,
                check_known_offender_dids: &[],
                check_blocking_intent_local_ids: &[local_id.as_str()],
                check_anchor_id_quorum_health: None,
                preverified_anchor_manifest: None,
            },
        )
        .expect_err("Blocking L2 intent must block preflight");
        assert_eq!(intent_err.code, "error.validation.intentPendingL2");
    }

    #[test]
    fn test_run_value_outflow_preflight_quorum_health_gates() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("preflight_quorum_gates"));
        let pw = "pw-preflight-quorum";
        let state = crate::test_support::create_test_state(crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        ));
        let mut s = state.lock_service().unwrap();
        let s1_sk = SigningKey::from_bytes(&[31u8; 32]);
        let s2_sk = SigningKey::from_bytes(&[32u8; 32]);
        let s3_sk = SigningKey::from_bytes(&[33u8; 32]);
        let manifest_t2 = make_three_server_manifest(&s1_sk, &s2_sk, &s3_sk, 2);
        let anchor_id = manifest_t2.rev1_anchor_id().unwrap();
        s.update_l2_anchor_manifest(manifest_t2, Some(pw)).unwrap();

        let missing_err = run_value_outflow_preflight(
            &state,
            &mut s,
            Some(pw),
            &ValueOutflowPreflight {
                require_restore_reconciled: false,
                check_known_offender_dids: &[],
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: Some([0xEE; 32]),
                preverified_anchor_manifest: None,
            },
        )
        .expect_err("Missing anchor manifest must fail preflight");
        assert_eq!(missing_err.code, "error.l2.anchorManifestMissing");

        // 1 banned -> 2 healthy == threshold 2 passes exact boundary.
        let mut offenders = humoco_wot::ServerOffenderList::new();
        offenders
            .revoked_lock_pubs
            .insert(s1_sk.verifying_key().to_bytes());
        crate::l2_lifecycle::save_server_offender_list(&mut s, &offenders, Some(pw)).unwrap();
        state.write_cache_slot_for_service(
            &s,
            |c| &mut c.server_offenders,
            Some(offenders.clone()),
        );

        run_value_outflow_preflight(
            &state,
            &mut s,
            Some(pw),
            &ValueOutflowPreflight {
                require_restore_reconciled: false,
                check_known_offender_dids: &[],
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: Some(anchor_id),
                preverified_anchor_manifest: None,
            },
        )
        .expect("2 healthy == threshold 2 must satisfy quorum health");

        // 2 banned -> 1 healthy < threshold 2 must fail with anchorQuorumUnhealthy.
        offenders
            .revoked_lock_pubs
            .insert(s2_sk.verifying_key().to_bytes());
        crate::l2_lifecycle::save_server_offender_list(&mut s, &offenders, Some(pw)).unwrap();
        state.write_cache_slot_for_service(&s, |c| &mut c.server_offenders, Some(offenders));

        let unhealthy_err = run_value_outflow_preflight(
            &state,
            &mut s,
            Some(pw),
            &ValueOutflowPreflight {
                require_restore_reconciled: false,
                check_known_offender_dids: &[],
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: Some(anchor_id),
                preverified_anchor_manifest: None,
            },
        )
        .expect_err("1 healthy / threshold 2 must return anchorQuorumUnhealthy");
        assert_eq!(unhealthy_err.code, "error.l2.anchorQuorumUnhealthy");
    }

    #[test]
    fn plan04_hop0_catchup_finds_voucher_via_target_child_fallback_on_non_split() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir(
            "preflight_catchup_fallback",
        ));
        let bob_guard = TempDirGuard(crate::test_support::temp_test_dir(
            "preflight_catchup_fallback_bob",
        ));
        let pw = "pw-catchup-fallback";
        let (mut alice, _) =
            test_utils::setup_service_with_profile(&dir_guard.0, &ACTORS.alice, "Alice", pw);
        let (bob, _) = test_utils::setup_service_with_profile(&bob_guard.0, &ACTORS.bob, "Bob", pw);
        alice.unlock_session(pw, 600).unwrap();

        let s1_sk = SigningKey::from_bytes(&[71u8; 32]);
        let s2_sk = SigningKey::from_bytes(&[72u8; 32]);
        let s3_sk = SigningKey::from_bytes(&[73u8; 32]);
        let mut manifest = make_three_server_manifest(&s1_sk, &s2_sk, &s3_sk, 2);
        let retain_q = human_money_core::humoco_proto::encode_quarter(2035, 4).unwrap();
        manifest.retain_until_quarter = retain_q;
        let anchor_nonce = [9u8; 32];
        let creator_mig_sk = alice
            .with_wallet_and_identity(|_, id| {
                human_money_core::services::l2_gateway::derive_anchor_mig_signing_key(
                    id,
                    &anchor_nonce,
                )
            })
            .unwrap()
            .unwrap();
        manifest.authority.creator_mig_pub = creator_mig_sk.verifying_key().to_bytes();
        let aid = manifest.rev1_anchor_id().unwrap();
        let tickets: Vec<human_money_core::humoco_proto::GenesisTicket> = [&s1_sk, &s2_sk, &s3_sk]
            .iter()
            .map(|sk| {
                let mut t = human_money_core::humoco_proto::GenesisTicket {
                    anchor_id: aid,
                    retain_until_quarter: retain_q,
                    issued_at: 1_760_000_000,
                    lock_pub: sk.verifying_key().to_bytes(),
                    bound_root_slot: None,
                    sig: [0u8; 64],
                };
                t.sig = sk.sign(&t.digest()).to_bytes();
                t
            })
            .collect();
        alice
            .register_l2_anchor_template_with_nonce(
                manifest.clone(),
                tickets,
                Some(&anchor_nonce),
                Some(pw),
            )
            .unwrap();

        let toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let mut stds = HashMap::new();
        stds.insert(
            human_money_core::test_utils::REGULAR_TEST_STANDARD
                .0
                .immutable
                .identity
                .uuid
                .clone(),
            toml.clone(),
        );
        let alice_id = alice.with_wallet(|w| w.get_user_id().to_string()).unwrap();
        let bob_id = bob.with_wallet(|w| w.get_user_id().to_string()).unwrap();
        let v = alice
            .create_new_voucher(
                &toml,
                human_money_core::models::voucher::NewVoucherData {
                    creator_profile: human_money_core::models::profile::PublicProfile {
                        id: Some(alice_id),
                        ..Default::default()
                    },
                    nominal_value: human_money_core::models::voucher::ValueDefinition {
                        amount: "50".into(),
                        ..Default::default()
                    },
                    validity_duration: Some("P2Y".into()),
                    layer2_anchor: Some(aid),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let init = &v.transactions[0];
        let ds_tag =
            human_money_core::services::l2_gateway::derive_challenge_tag_bytes(init).unwrap();
        let root_slot = human_money_core::humoco_proto::derive_slot(&aid, &ds_tag);
        let gen_pub = human_money_core::crypto::decode_bs58_fixed::<32>(
            init.sender_ephemeral_pub.as_deref().unwrap(),
            "gen_pub",
        )
        .unwrap();
        let root_mig_sig = human_money_core::services::l2_gateway::sign_root_mig_auth(
            &creator_mig_sk,
            &aid,
            &root_slot,
            &gen_pub,
        );
        alice
            .register_l2_root_mig_sig(&init.t_id, root_mig_sig, Some(pw))
            .unwrap();
        let orig_lid = alice
            .with_wallet(|w| {
                w.voucher_store
                    .vouchers
                    .iter()
                    .find(|(_, inst)| inst.voucher.voucher_id == v.voucher_id)
                    .map(|(k, _)| k.clone())
                    .unwrap()
            })
            .unwrap();
        alice
            .create_transfer_bundle_with_l2_intents(
                human_money_core::wallet::types::MultiTransferRequest {
                    recipient_id: bob_id,
                    sources: vec![human_money_core::wallet::types::SourceTransfer {
                        local_instance_id: orig_lid.clone(),
                        amount_to_send: "20".into(),
                    }],
                    notes: None,
                    sender_profile_name: None,
                    use_privacy_mode: Some(false),
                    wot_sync_json: None,
                    contact_card_json: None,
                },
                &stds,
                None,
                Some(pw),
                0,
            )
            .unwrap();

        let mut intent = alice.pending_l2_send_intent(&orig_lid).unwrap();
        // Force stored voucher lookup IDs to miss, proving hop-0 catchup depends purely on `intent.entries`
        // and re-mines `pow_nonce` in-place when `pow_base_bits` increases.
        intent.created_change_local_id = Some("non-existent-change-id".into());
        intent.local_instance_id = "non-existent-orig-id".into();
        let (entries, _) = build_hop0_catchup_for_intent(&intent, 8, None)
            .expect("hop-0 intent catchup must succeed purely from intent.entries");
        assert!(entries.len() >= 2);
        for hex_entry in &entries {
            let wire = hex::decode(hex_entry).unwrap();
            let entry = human_money_core::humoco_proto::LockEntry::from_wire_bytes(&wire).unwrap();
            let req_bits =
                human_money_core::humoco_proto::crypto::required_lock_pow_bits(8, entry.depth);
            assert!(
                human_money_core::humoco_proto::crypto::verify_lock_pow(
                    &entry.slot,
                    &entry.child_lock,
                    entry.depth,
                    entry.pow_nonce,
                    req_bits,
                ),
                "re-mined catchup entry at depth {} must satisfy >= {req_bits} bits PoW",
                entry.depth
            );
        }
        // Negative boundary: catchup starting at depth > 0 must return None.
        let mut non_hop0 = intent.clone();
        non_hop0.entries[0].depth = 1;
        assert!(
            build_hop0_catchup_for_intent(&non_hop0, 0, None).is_none(),
            "depth > 0 intent entries must not produce a hop-0 catchup batch"
        );

        // Positive + Negative QC filtering: verified hop-0 QC from profile_qcs MUST be preserved,
        // while a forged-signature QC MUST be dropped.
        let e0 = &intent.entries[0];
        let e0_hash = e0.entry_hash().unwrap();
        let make_qc_receipt = |sk: &SigningKey, sig_override: Option<[u8; 64]>| {
            let lp = sk.verifying_key().to_bytes();
            let mut r = human_money_core::humoco_proto::types::LockReceipt {
                kind: human_money_core::humoco_proto::types::LockReceiptKind::FirstWrite,
                lock_pub: lp,
                bucket: human_money_core::humoco_proto::derive_bucket(&aid, &lp),
                slot: e0.slot,
                child_lock: e0.child_lock,
                entry_hash: e0_hash,
                retain_until_quarter: retain_q,
                manifest_revision: manifest.revision,
                write_seq: 1,
                bucket_head: [7u8; 32],
                recipient_nonce: [8u8; 32],
                sig: [0u8; 64],
            };
            r.sig = sig_override.unwrap_or_else(|| sk.sign(&r.digest()).to_bytes());
            r
        };
        let valid_qc = human_money_core::humoco_proto::types::QuorumCertificate {
            slot: e0.slot,
            child_lock: e0.child_lock,
            receipts: vec![make_qc_receipt(&s1_sk, None), make_qc_receipt(&s2_sk, None)],
        };
        let mut forged_qc = valid_qc.clone();
        forged_qc.child_lock = [0x99; 32];
        let mut profile_qcs = std::collections::BTreeMap::new();
        profile_qcs.insert(init.t_id.clone(), vec![forged_qc, valid_qc.clone()]);
        let (_, returned_qcs) = build_hop0_catchup_for_intent(&intent, 8, Some(&profile_qcs))
            .expect("hop-0 catchup with profile QCs must succeed");
        assert_eq!(
            returned_qcs,
            vec![valid_qc],
            "hop-0 catchup must preserve verified profile QC and filter forged QC"
        );
    }
}
