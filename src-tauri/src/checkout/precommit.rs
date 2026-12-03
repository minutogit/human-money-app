use super::execute::resolve_manifest_upgrade_after_dispatch;
use super::*;
use std::collections::{HashMap, HashSet};

use human_money_core::humoco_proto::{
    crypto::DEFAULT_LOCK_POW_BASE_BITS, manifest::AnchorManifest, types::LockPubKey,
};
use human_money_core::models::layer2_api::LockEntry;
use human_money_core::services::{bundle_processor, l2_gateway};
use human_money_core::Voucher;

use crate::{models::FrontendError, sync_client, AppState};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum PrecommitL2Verification {
    OfflineOnly,
    CleanQuorum {
        quorum_certificates: Vec<(
            String,
            Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
        )>,
    },
    PastRetentionNeedsManualReview {
        quorum_certificates: Vec<(
            String,
            Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
        )>,
        reason: String,
    },
    ConflictDetected {
        quorum_certificates: Vec<(
            String,
            Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
        )>,
        competing_entries: Vec<(LockEntry, u32)>,
    },
    RetryLater {
        reason: String,
    },
}

#[derive(Debug)]
enum VoucherPrecommitState {
    CleanQuorum,
    PastRetentionNeedsManualReview(String),
    VerifiedConflict(Vec<(LockEntry, u32)>),
    Unsettled(String),
}

type PrecommitRequestChunk = Vec<(
    human_money_core::humoco_proto::manifest::ServerEntry,
    human_money_core::models::layer2_api::SyncLockBatchRequest,
)>;

type PrecommitBatchPayload = (
    Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
    Vec<LockEntry>,
    Vec<PrecommitRequestChunk>,
    [u8; 32],
);

#[allow(clippy::too_many_arguments)]
fn collect_prefix_qcs_and_build_precommit_batch(
    state: &AppState,
    session: &crate::session::SessionToken,
    opened_bundle: &human_money_core::models::profile::TransactionBundle,
    voucher: &human_money_core::Voucher,
    anchor_id: &[u8; 32],
    manifest: &AnchorManifest,
    pow_base_bits: u32,
    password: Option<&str>,
) -> Result<PrecommitBatchPayload, FrontendError> {
    let anchor_hex = hex::encode(anchor_id);
    let init_tid = voucher.transactions.first().map(|t| t.t_id.as_str());
    let (
        voucher_qcs,
        first_unconfirmed,
        merged_qcs,
        merged_causal,
        init_mig_sig,
        merged_tickets,
        known_heads,
    ) = state.with_session_required(
        session,
        "Wallet session changed during pre-commit L2 verification",
        |service| {
            let known_heads =
                crate::state::load_known_head_receipts_for_anchor(service, anchor_id, password)?;
            let (merged_qcs, merged_causal, init_mig_sig, merged_tickets) = service
                .with_wallet(|w| {
                    let init_mig_sig = init_tid.and_then(|id| {
                        opened_bundle.root_mig_sig_for(id).or_else(|| {
                            w.profile.l2_root_mig_sigs.get(id).and_then(|h| {
                                human_money_core::humoco_proto::decode_hex_fixed::<64>(h).ok()
                            })
                        })
                    });
                    let mut merged_causal = opened_bundle.causal_outputs.clone();
                    for tx in &voucher.transactions {
                        if !merged_causal.contains_key(&tx.t_id) {
                            if let Some(co) = w.profile.l2_causal_outputs.get(&tx.t_id) {
                                merged_causal.insert(tx.t_id.clone(), co.clone());
                            }
                        }
                    }
                    let mut merged_qcs = Vec::new();
                    let _ = l2_gateway::merge_existing_quorum_certificates(
                        &mut merged_qcs,
                        &opened_bundle.quorum_certificates,
                        manifest,
                        anchor_id,
                        None,
                        bundle_processor::MAX_QUORUM_CERTIFICATES_PER_VOUCHER,
                    );
                    if let Some(profile_qcs) =
                        init_tid.and_then(|id| w.profile.l2_quorum_certificates.get(id))
                    {
                        let _ = l2_gateway::merge_existing_quorum_certificates(
                            &mut merged_qcs,
                            profile_qcs,
                            manifest,
                            anchor_id,
                            None,
                            bundle_processor::MAX_QUORUM_CERTIFICATES_PER_VOUCHER,
                        );
                    }
                    let mut merged_tickets = opened_bundle.genesis_tickets.clone();
                    if let Some(profile_tickets) = w.profile.l2_genesis_tickets.get(&anchor_hex) {
                        for pt in profile_tickets {
                            if pt.anchor_id == *anchor_id
                                && !merged_tickets.iter().any(|t| t.lock_pub == pt.lock_pub)
                            {
                                merged_tickets.push(pt.clone());
                            }
                        }
                    }
                    (merged_qcs, merged_causal, init_mig_sig, merged_tickets)
                })
                .map_err(FrontendError::from)?;

            let first_unconfirmed =
                l2_gateway::first_unconfirmed_hop_index(voucher, manifest, &merged_qcs)
                    .map_err(FrontendError::from)?;
            let mut voucher_qcs = Vec::new();
            for tx in &voucher.transactions[..first_unconfirmed] {
                if let Ok(child) =
                    human_money_core::crypto::decode_bs58_fixed::<32>(&tx.t_id, "t_id")
                {
                    if let Some(qc) = merged_qcs.iter().find(|q| q.child_lock == child) {
                        voucher_qcs.push(qc.clone());
                    }
                }
            }
            Ok((
                voucher_qcs,
                first_unconfirmed,
                merged_qcs,
                merged_causal,
                init_mig_sig,
                merged_tickets,
                known_heads,
            ))
        },
    )?;

    if first_unconfirmed >= voucher.transactions.len() {
        return Ok((voucher_qcs, Vec::new(), Vec::new(), [0u8; 32]));
    }

    let entries = l2_gateway::build_voucher_lock_batch_prefer_hop0(
        voucher,
        first_unconfirmed,
        &merged_causal,
        init_mig_sig,
        pow_base_bits,
    )
    .map_err(FrontendError::from)?;
    let nonce = random_non_zero_nonce();
    let request_chunks = l2_gateway::build_per_server_chunked_batch_requests(
        anchor_id,
        manifest,
        &merged_tickets,
        &entries,
        &nonce,
        &known_heads,
        &merged_qcs,
        &[],
        false,
        0,
    )
    .map_err(FrontendError::from)?;

    Ok((voucher_qcs, entries, request_chunks, nonce))
}

#[allow(clippy::too_many_arguments)]
async fn resolve_voucher_precommit_manifest(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    opened_bundle: &human_money_core::models::profile::TransactionBundle,
    voucher: &human_money_core::Voucher,
    anchor_id: &[u8; 32],
    guarantor_dids: &[String],
    password: Option<&str>,
) -> Result<Option<AnchorManifest>, FrontendError> {
    let anchor_hex = hex::encode(anchor_id);
    let local_manifest = state.with_session_required(
        session,
        "Wallet session changed during pre-commit L2 verification",
        |service| {
            let bundled = opened_bundle.anchor_manifest_for(anchor_id).cloned();
            let stored = service
                .with_wallet(|w| w.profile.l2_anchor_manifests.get(&anchor_hex).cloned())
                .map_err(FrontendError::from)?;
            Ok(match (bundled, stored) {
                (Some(b), Some(s)) if s.revision > b.revision => Some(s),
                (Some(b), _) => Some(b),
                (None, s) => s,
            })
        },
    )?;

    match local_manifest {
        Some(m) => Ok(Some(m)),
        None => {
            crate::l2_lifecycle::discover_anchor_manifest(
                state,
                session,
                client,
                anchor_id,
                voucher.creator_profile.id.as_deref(),
                guarantor_dids,
                password,
            )
            .await
        }
    }
}

struct PrecommitDispatchEvidence {
    all_competing_entries: Vec<LockEntry>,
    all_receipts_for_equiv: Vec<human_money_core::humoco_proto::types::LockReceipt>,
    all_equiv_proofs: Vec<human_money_core::humoco_proto::types::EquivocationProof>,
    dispatch: crate::gateway_resolver::CommitteeDispatchResult,
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_voucher_precommit_with_retry(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    opened_bundle: &human_money_core::models::profile::TransactionBundle,
    voucher: &human_money_core::Voucher,
    anchor_id: &[u8; 32],
    guarantor_dids: &[String],
    active_lifecycle: &mut crate::settings::InternalLifecycleState,
    manifest: &mut AnchorManifest,
    pow_base_bits: &mut u32,
    voucher_qcs: &mut Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
    entries: &mut Vec<LockEntry>,
    expected_nonce: &mut [u8; 32],
    mut request_chunks: Vec<PrecommitRequestChunk>,
    password: Option<&str>,
) -> Result<PrecommitDispatchEvidence, FrontendError> {
    let mut dispatch = crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
        client,
        &request_chunks,
        CHECKOUT_BATCH_TIMEOUT,
        &active_lifecycle.l2_probe_cache,
    )
    .await;
    if let Some(wave0) = request_chunks.first() {
        crate::gateway_resolver::retry_422_missing_parent_from_hop0(
            client,
            CHECKOUT_BATCH_TIMEOUT,
            &active_lifecycle.l2_probe_cache,
            wave0,
            &mut dispatch,
            || {
                super::execute::build_checkout_hop0_catchup(
                    state,
                    session,
                    voucher,
                    opened_bundle,
                    *pow_base_bits,
                )
            },
        )
        .await;
    }
    let mut all_competing_entries = dispatch.competing_entries.clone();
    let mut all_receipts_for_equiv = dispatch.receipts.clone();
    let mut all_equiv_proofs = dispatch.equivocation_proofs.clone();
    for qc in &opened_bundle.quorum_certificates {
        all_receipts_for_equiv.extend(qc.receipts.iter().cloned());
    }

    // H7/H10: Bounded single retry after `409 epoch_frozen` / `410 revoked` relocation / unreachable manifest upgrade
    let upgrade = resolve_manifest_upgrade_after_dispatch(
        state,
        session,
        client,
        anchor_id,
        voucher.creator_profile.id.as_deref(),
        guarantor_dids,
        active_lifecycle,
        manifest,
        &dispatch,
        password,
    )
    .await?;
    if upgrade.upgraded_manifest.is_some() || upgrade.relocated {
        let upgraded = upgrade.upgraded_manifest.is_some();
        let fresh_lifecycle = state.with_session_required(
            session,
            "Wallet session changed during pre-commit manifest upgrade",
            |service| {
                if let Some((newer_manifest, upgraded_pow_bits)) = upgrade.upgraded_manifest {
                    *manifest = newer_manifest.clone();
                    *pow_base_bits = (*pow_base_bits).max(upgraded_pow_bits);
                    service
                        .update_l2_anchor_manifest(newer_manifest, password)
                        .map_err(FrontendError::from)?;
                }
                state
                    .get_or_load_internal_lifecycle(service, password)
                    .map_err(FrontendError::from)
            },
        )?;
        *active_lifecycle = fresh_lifecycle;
        if upgraded {
            let rebuilt = collect_prefix_qcs_and_build_precommit_batch(
                state,
                session,
                opened_bundle,
                voucher,
                anchor_id,
                manifest,
                *pow_base_bits,
                password,
            )?;
            *voucher_qcs = rebuilt.0;
            *entries = rebuilt.1;
            request_chunks = rebuilt.2;
            *expected_nonce = rebuilt.3;
            if !request_chunks.is_empty() {
                let mut dispatch2 = crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                    client,
                    &request_chunks,
                    CHECKOUT_BATCH_TIMEOUT,
                    &active_lifecycle.l2_probe_cache,
                )
                .await;
                if let Some(wave0) = request_chunks.first() {
                    crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                        client,
                        CHECKOUT_BATCH_TIMEOUT,
                        &active_lifecycle.l2_probe_cache,
                        wave0,
                        &mut dispatch2,
                        || {
                            super::execute::build_checkout_hop0_catchup(
                                state,
                                session,
                                voucher,
                                opened_bundle,
                                *pow_base_bits,
                            )
                        },
                    )
                    .await;
                }
                all_competing_entries.extend(dispatch2.competing_entries.iter().cloned());
                all_receipts_for_equiv.extend(dispatch2.receipts.iter().cloned());
                all_equiv_proofs.extend(dispatch2.equivocation_proofs.iter().cloned());
                dispatch = dispatch2;
            }
        } else {
            let pending_retry_pubs: HashSet<LockPubKey> = dispatch
                .pending_retries
                .iter()
                .map(|(s, _)| s.lock_pub)
                .collect();
            let mut retried_pubs = upgrade.relocated_lock_pubs.clone();
            retried_pubs.extend(pending_retry_pubs);
            let retry_chunks: Vec<PrecommitRequestChunk> = request_chunks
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
                let mut dispatch2 = crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                    client,
                    &retry_chunks,
                    CHECKOUT_BATCH_TIMEOUT,
                    &active_lifecycle.l2_probe_cache,
                )
                .await;
                if let Some(wave0) = retry_chunks.first() {
                    crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                        client,
                        CHECKOUT_BATCH_TIMEOUT,
                        &active_lifecycle.l2_probe_cache,
                        wave0,
                        &mut dispatch2,
                        || {
                            super::execute::build_checkout_hop0_catchup(
                                state,
                                session,
                                voucher,
                                opened_bundle,
                                *pow_base_bits,
                            )
                        },
                    )
                    .await;
                }
                all_competing_entries.extend(dispatch2.competing_entries.iter().cloned());
                all_receipts_for_equiv.extend(dispatch2.receipts.iter().cloned());
                all_equiv_proofs.extend(dispatch2.equivocation_proofs.iter().cloned());
                merge_receipts_dedup(&mut dispatch.receipts, dispatch2.receipts);
                crate::gateway_resolver::replace_retried_pending_retries(
                    &mut dispatch,
                    &retried_pubs,
                    dispatch2.pending_retries,
                );
            }
        }
    }

    Ok(PrecommitDispatchEvidence {
        all_competing_entries,
        all_receipts_for_equiv,
        all_equiv_proofs,
        dispatch,
    })
}

fn collect_verified_precommit_conflicts(
    voucher: &human_money_core::Voucher,
    anchor_id: &[u8; 32],
    manifest: &AnchorManifest,
    all_competing_entries: &[LockEntry],
) -> Vec<(LockEntry, u32)> {
    // K1: Verify each competing entry cryptographically against this voucher's hops
    // and creator_mig_pub before counting it as VerifiedConflict (always using
    // historical DEFAULT_LOCK_POW_BASE_BITS, never live server pow_base_bits).
    let mut verified_conflicts: Vec<(LockEntry, u32)> = Vec::new();
    for ce in all_competing_entries {
        let is_valid_conflict = voucher.transactions.iter().any(|hop_tx| {
            let Ok(ds_tag) = l2_gateway::derive_challenge_tag_bytes(hop_tx) else {
                return false;
            };
            if human_money_core::humoco_proto::derive_slot(anchor_id, &ds_tag) != ce.slot {
                return false;
            }
            let Ok(local_t_id) =
                human_money_core::crypto::decode_bs58_fixed::<32>(&hop_tx.t_id, "hop.t_id")
            else {
                return false;
            };
            if ce.child_lock == local_t_id {
                return false;
            }
            l2_gateway::verify_competing_entry_and_build_fingerprint(
                anchor_id,
                &ds_tag,
                ce,
                voucher,
                Some(&manifest.authority.creator_mig_pub),
                DEFAULT_LOCK_POW_BASE_BITS,
            )
            .is_ok()
        });
        if is_valid_conflict
            && !verified_conflicts
                .iter()
                .any(|(existing, _)| existing == ce)
        {
            verified_conflicts.push((ce.clone(), DEFAULT_LOCK_POW_BASE_BITS));
        }
    }
    verified_conflicts
}

#[allow(clippy::too_many_arguments)]
fn verify_precommit_quorum_receipts(
    voucher: &human_money_core::Voucher,
    anchor_id: &[u8; 32],
    manifest: &AnchorManifest,
    offenders: &humoco_wot::ServerOffenderList,
    entries: &[LockEntry],
    expected_nonce: &[u8; 32],
    receipts: &[human_money_core::humoco_proto::types::LockReceipt],
    voucher_qcs: &mut Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
) -> VoucherPrecommitState {
    let init_deletable_at_checked = match voucher
        .transactions
        .first()
        .and_then(|t| t.deletable_at.as_deref())
    {
        Some(raw) => human_money_core::services::utils::parse_timestamp_ms(raw)
            .ok()
            .map(Some),
        None => Some(None),
    };
    match (init_deletable_at_checked, manifest.committee()) {
        (None, _) => VoucherPrecommitState::Unsettled(format!(
            "PoST L2 voucher {} has invalid init.deletable_at timestamp",
            voucher.voucher_id
        )),
        (Some(Some(del_ms)), _)
            if !human_money_core::humoco_proto::retention_covers(
                del_ms,
                manifest.retain_until_quarter,
            ) =>
        {
            VoucherPrecommitState::Unsettled(format!(
                "PoST L2 manifest retention does not cover init.deletable_at for voucher {}",
                voucher.voucher_id
            ))
        }
        (_, Err(e)) => VoucherPrecommitState::Unsettled(format!(
            "PoST L2 committee manifest invalid for voucher {}: {}",
            voucher.voucher_id, e
        )),
        (Some(init_deletable_at_ms), Ok(committee)) => {
            let admin_by_lock: HashMap<LockPubKey, [u8; 32]> = manifest
                .servers
                .iter()
                .map(|s| (s.lock_pub, s.admin_pub))
                .collect();
            let mut all_entries_ok = true;
            for entry_req in entries {
                let Ok(expected_entry_hash) = entry_req.entry_hash() else {
                    all_entries_ok = false;
                    break;
                };
                let mut valid_receipts = Vec::new();
                let mut seen_pubs = HashSet::new();
                for r in receipts {
                    if matches!(
                        r.kind,
                        human_money_core::humoco_proto::types::LockReceiptKind::FirstWrite
                    ) && r.slot == entry_req.slot
                        && r.child_lock == entry_req.child_lock
                        && r.entry_hash == expected_entry_hash
                        && &r.recipient_nonce == expected_nonce
                        && r.bucket
                            == human_money_core::humoco_proto::derive_bucket(anchor_id, &r.lock_pub)
                        && committee.contains(&r.lock_pub)
                        && !crate::l2_lifecycle::is_server_key_revoked(
                            offenders,
                            &r.lock_pub,
                            admin_by_lock.get(&r.lock_pub),
                        )
                        && r.retain_until_quarter == manifest.retain_until_quarter
                        && r.manifest_revision == manifest.revision
                        && init_deletable_at_ms.is_none_or(|del_ms| {
                            human_money_core::humoco_proto::retention_covers(
                                del_ms,
                                r.retain_until_quarter,
                            )
                        })
                        && r.verify_signature()
                        && seen_pubs.insert(r.lock_pub)
                    {
                        valid_receipts.push(r.clone());
                    }
                }
                let qc = human_money_core::humoco_proto::types::QuorumCertificate {
                    slot: entry_req.slot,
                    child_lock: entry_req.child_lock,
                    receipts: valid_receipts,
                };
                if qc
                    .verify_with_anchor_and_revision(
                        &committee,
                        anchor_id,
                        manifest.retain_until_quarter,
                        manifest.revision,
                    )
                    .is_ok()
                {
                    voucher_qcs.push(qc);
                } else {
                    all_entries_ok = false;
                    break;
                }
            }
            if all_entries_ok {
                VoucherPrecommitState::CleanQuorum
            } else {
                VoucherPrecommitState::Unsettled(format!(
                    "PoST L2 committee verification incomplete for voucher {} (threshold Q={})",
                    voucher.voucher_id, manifest.threshold
                ))
            }
        }
    }
}

/// Verifies an incoming `TransactionBundle` against its Layer-2 Sync-Lock committee(s) BEFORE
/// committing any voucher into `VoucherStore` (K1 fail-closed per-voucher pre-commit contract).
pub(crate) async fn verify_bundle_l2_precommit(
    state: &AppState,
    session: &crate::session::SessionToken,
    bundle: &[u8],
    password: Option<&str>,
) -> Result<PrecommitL2Verification, FrontendError> {
    let (opened_bundle, own_user_id) = state.with_session_required(
        session,
        "Wallet session changed before pre-commit L2 verification",
        |service| {
            service
                .with_wallet_and_identity(|wallet, identity| {
                    let b = bundle_processor::open_and_verify_bundle(identity, bundle)?;
                    Ok::<_, human_money_core::Error>((b, wallet.get_user_id().to_string()))
                })
                .map_err(FrontendError::from)?
                .map_err(FrontendError::from)
        },
    )?;

    let anchored_vouchers: Vec<human_money_core::Voucher> = opened_bundle
        .vouchers
        .iter()
        .filter(|v| v.layer2_anchor.is_some())
        .cloned()
        .collect();
    if anchored_vouchers.is_empty() {
        return Ok(PrecommitL2Verification::OfflineOnly);
    }

    let mut active_lifecycle = state.with_session_required(
        session,
        "Wallet session changed before pre-commit L2 verification",
        |service| {
            state
                .get_or_load_internal_lifecycle(service, password)
                .map_err(FrontendError::from)
        },
    )?;
    let client = sync_client::create_sync_http_client();

    let mut quorum_certificates: Vec<(
        String,
        Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
    )> = Vec::new();
    let mut competing_entries: Vec<(LockEntry, u32)> = Vec::new();
    let mut retry_reason: Option<String> = None;
    let mut past_retention_reason: Option<String> = None;

    for voucher in &anchored_vouchers {
        let Some(anchor_id) = voucher.layer2_anchor else {
            continue;
        };
        let init_t_id = voucher
            .transactions
            .first()
            .map(|t| t.t_id.clone())
            .unwrap_or_default();
        let guarantor_dids: Vec<String> = voucher
            .signatures
            .iter()
            .filter(|s| s.role.eq_ignore_ascii_case("guarantor"))
            .map(|s| s.signer_id.clone())
            .collect();

        let Some(mut manifest) = resolve_voucher_precommit_manifest(
            state,
            session,
            &client,
            &opened_bundle,
            voucher,
            &anchor_id,
            &guarantor_dids,
            password,
        )
        .await?
        else {
            if retry_reason.is_none() {
                retry_reason = Some(format!(
                    "Anchor manifest unavailable for voucher {}",
                    voucher.voucher_id
                ));
            }
            continue;
        };

        let is_creator_redeem = l2_gateway::is_creator_redeem_for_recipient(voucher, &own_user_id);
        let now_ms = super::now().unwrap_or(0);
        if is_creator_redeem
            && l2_gateway::is_past_l2_retention_ms(voucher, Some(&manifest), now_ms)
                .unwrap_or(false)
        {
            let msg = format!(
                "PoST L2 creator redeem {} is past bucket retention deadline; manual courtesy confirmation required",
                voucher.voucher_id
            );
            if past_retention_reason.is_none() {
                past_retention_reason = Some(msg);
            }
            continue;
        }

        let mut pow_base_bits = crate::services::common::max_pow_base_bits_for_servers(
            &active_lifecycle,
            manifest.servers.iter().map(|s| s.lock_pub),
        );

        let (mut voucher_qcs, mut entries, request_chunks, mut expected_nonce) =
            collect_prefix_qcs_and_build_precommit_batch(
                state,
                session,
                &opened_bundle,
                voucher,
                &anchor_id,
                &manifest,
                pow_base_bits,
                password,
            )?;

        let voucher_state = if entries.is_empty() {
            VoucherPrecommitState::CleanQuorum
        } else {
            let mut evidence = dispatch_voucher_precommit_with_retry(
                state,
                session,
                &client,
                &opened_bundle,
                voucher,
                &anchor_id,
                &guarantor_dids,
                &mut active_lifecycle,
                &mut manifest,
                &mut pow_base_bits,
                &mut voucher_qcs,
                &mut entries,
                &mut expected_nonce,
                request_chunks,
                password,
            )
            .await?;

            if entries.is_empty() {
                VoucherPrecommitState::CleanQuorum
            } else {
                if let Some(eq) = l2_gateway::detect_equivocation(&evidence.all_receipts_for_equiv)
                {
                    evidence.all_equiv_proofs.push(eq);
                }
                let has_equivocation = !evidence.all_equiv_proofs.is_empty();
                let offenders = state.with_session_required(
                    session,
                    "Wallet session changed before recording PoST L2 check receipts",
                    |service| {
                        if has_equivocation {
                            let now_secs = sync_client::current_unix_timestamp().max(1);
                            for eq in &evidence.all_equiv_proofs {
                                if let Err(e) =
                                    crate::l2_lifecycle::record_equivocation_and_refresh_cache(
                                        state,
                                        service,
                                        &active_lifecycle.l2_probe_cache,
                                        eq,
                                        now_secs,
                                        password,
                                    )
                                {
                                    log::warn!(
                                        "Failed to record server equivocation proof: {}",
                                        e.message
                                    );
                                }
                            }
                        }
                        crate::state::record_known_head_receipts(
                            service,
                            &anchor_id,
                            &evidence.all_receipts_for_equiv,
                            password,
                        )?;
                        state.get_or_load_server_offender_list(service, password)
                    },
                )?;

                let verified_conflicts = collect_verified_precommit_conflicts(
                    voucher,
                    &anchor_id,
                    &manifest,
                    &evidence.all_competing_entries,
                );

                classify_precommit_voucher_state(
                    voucher,
                    &anchor_id,
                    &manifest,
                    &offenders,
                    &entries,
                    &expected_nonce,
                    verified_conflicts,
                    has_equivocation,
                    is_creator_redeem,
                    evidence.dispatch.had_retention_expired,
                    &evidence.dispatch.receipts,
                    &mut voucher_qcs,
                )
            }
        };

        match voucher_state {
            VoucherPrecommitState::CleanQuorum => {}
            VoucherPrecommitState::PastRetentionNeedsManualReview(reason) => {
                if past_retention_reason.is_none() {
                    past_retention_reason = Some(reason);
                }
            }
            VoucherPrecommitState::VerifiedConflict(conflicts) => {
                for entry_with_pow in conflicts {
                    if !competing_entries
                        .iter()
                        .any(|(existing, _)| existing == &entry_with_pow.0)
                    {
                        competing_entries.push(entry_with_pow);
                    }
                }
            }
            VoucherPrecommitState::Unsettled(reason) => {
                if retry_reason.is_none() {
                    retry_reason = Some(reason);
                }
            }
        }

        if !init_t_id.is_empty() && !voucher_qcs.is_empty() {
            quorum_certificates.push((init_t_id, voucher_qcs));
        }
    }

    // K1 fail-closed: EVERY anchored voucher must be settled (CleanQuorum or VerifiedConflict).
    // Even one Unsettled voucher prevents committing the bundle.
    if let Some(reason) = retry_reason {
        return Ok(PrecommitL2Verification::RetryLater { reason });
    }
    if !competing_entries.is_empty() {
        return Ok(PrecommitL2Verification::ConflictDetected {
            quorum_certificates,
            competing_entries,
        });
    }
    if let Some(reason) = past_retention_reason {
        return Ok(PrecommitL2Verification::PastRetentionNeedsManualReview {
            quorum_certificates,
            reason,
        });
    }
    Ok(PrecommitL2Verification::CleanQuorum {
        quorum_certificates,
    })
}

#[allow(clippy::too_many_arguments)]
fn classify_precommit_voucher_state(
    voucher: &Voucher,
    anchor_id: &[u8; 32],
    manifest: &AnchorManifest,
    offenders: &humoco_wot::ServerOffenderList,
    entries: &[LockEntry],
    expected_nonce: &[u8; 32],
    verified_conflicts: Vec<(LockEntry, u32)>,
    has_equivocation: bool,
    is_creator_redeem: bool,
    had_retention_expired: bool,
    receipts: &[human_money_core::humoco_proto::types::LockReceipt],
    voucher_qcs: &mut Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
) -> VoucherPrecommitState {
    if !verified_conflicts.is_empty() {
        return VoucherPrecommitState::VerifiedConflict(verified_conflicts);
    }
    if has_equivocation {
        return VoucherPrecommitState::Unsettled(format!(
            "PoST L2 committee equivocation detected for voucher {}",
            voucher.voucher_id
        ));
    }
    let quorum_state = verify_precommit_quorum_receipts(
        voucher,
        anchor_id,
        manifest,
        offenders,
        entries,
        expected_nonce,
        receipts,
        voucher_qcs,
    );
    if matches!(quorum_state, VoucherPrecommitState::Unsettled(_))
        && is_creator_redeem
        && had_retention_expired
    {
        VoucherPrecommitState::PastRetentionNeedsManualReview(format!(
            "PoST L2 committee reported 410 retention_expired for creator redeem {}; manual courtesy confirmation required",
            voucher.voucher_id
        ))
    } else {
        quorum_state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use human_money_core::humoco_proto::{
        encode_quarter,
        manifest::{AnchorAuthority, NominatedBy},
    };

    #[test]
    fn equivocation_takes_precedence_over_410_retention_expired_for_creator_redeem() {
        let sk = SigningKey::from_bytes(&[71u8; 32]);
        let retain_q = encode_quarter(2035, 4).unwrap();
        let manifest = AnchorManifest {
            revision: 1,
            threshold: 1,
            servers: vec![crate::sync_client::signed_server_entry_for_test(
                "https://s1.example/sync.php",
                "https://s1.example/d",
                &sk,
                sk.verifying_key().to_bytes(),
                NominatedBy::Creator,
            )],
            successors: vec![],
            authority: AnchorAuthority {
                creator_mig_pub: [1u8; 32],
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let anchor_id = manifest.rev1_anchor_id().unwrap();
        let voucher = Voucher::default();
        let mut qcs = Vec::new();
        let state = classify_precommit_voucher_state(
            &voucher,
            &anchor_id,
            &manifest,
            &humoco_wot::ServerOffenderList::default(),
            &[],
            &[9u8; 32],
            Vec::new(),
            true,
            true,
            true,
            &[],
            &mut qcs,
        );
        assert!(
            matches!(state, VoucherPrecommitState::Unsettled(ref msg) if msg.contains("equivocation")),
            "equivocation must block PastRetentionNeedsManualReview and stay Unsettled, got {:?}",
            state
        );
    }
}
