use super::dispatch::resolve_manifest_upgrade_after_dispatch;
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
pub struct OwnedGreenCheckout {
    pub voucher_init_t_id: String,
    pub voucher_tip_t_id: String,
    pub manifest: AnchorManifest,
    pub expected_recipient_nonce: [u8; 32],
    pub receipts: Vec<human_money_core::humoco_proto::types::LockReceipt>,
    pub base_trusted_servers: Vec<LockPubKey>,
    pub independently_pinned_creator_keys: Vec<LockPubKey>,
    pub trusted_guarantor_ids: Vec<String>,
}

impl OwnedGreenCheckout {
    pub(crate) fn as_borrowed(&self) -> human_money_core::ReceiveGreenCheckout<'_> {
        human_money_core::ReceiveGreenCheckout {
            voucher_init_t_id: &self.voucher_init_t_id,
            voucher_tip_t_id: &self.voucher_tip_t_id,
            manifest: &self.manifest,
            expected_recipient_nonce: &self.expected_recipient_nonce,
            receipts: &self.receipts,
            base_trusted_servers: &self.base_trusted_servers,
            independently_pinned_creator_keys: &self.independently_pinned_creator_keys,
            trusted_guarantor_ids: &self.trusted_guarantor_ids,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum PrecommitL2Verification {
    OfflineOnly,
    CleanQuorum {
        quorum_certificates: Vec<(
            String,
            Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
        )>,
        #[serde(default)]
        green_checkouts: Vec<OwnedGreenCheckout>,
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
    let (voucher_qcs, sidecars, known_heads) = state.with_session_required(
        session,
        "Wallet session changed during pre-commit L2 verification",
        |service| {
            let known_heads =
                crate::state::load_known_head_receipts_for_anchor(service, anchor_id, password)?;
            let sidecars = service
                .with_wallet(|w| {
                    l2_gateway::merge_verified_voucher_l2_sidecars(
                        voucher,
                        anchor_id,
                        manifest,
                        opened_bundle,
                        Some(&w.profile),
                    )
                })
                .map_err(FrontendError::from)?;

            let voucher_qcs: Vec<_> = sidecars
                .quorum_certificates
                .iter()
                .filter(|qc| qc.manifest_revision().ok() == Some(manifest.revision))
                .cloned()
                .collect();
            Ok((voucher_qcs, sidecars, known_heads))
        },
    )?;

    if voucher.transactions.is_empty() {
        return Ok((voucher_qcs, Vec::new(), Vec::new(), [0u8; 32]));
    }

    // Law 2 / B2: always build full chain 0..=k and chunk sequentially (<= 64 per request).
    let entries = l2_gateway::build_voucher_lock_batch(
        voucher,
        0,
        &sidecars.causal_outputs,
        sidecars.init_mig_sig,
        pow_base_bits,
    )
    .map_err(FrontendError::from)?;
    let nonce = random_non_zero_nonce();
    let request_chunks = l2_gateway::build_per_server_chunked_batch_requests(
        anchor_id,
        manifest,
        &sidecars.genesis_tickets,
        &entries,
        &nonce,
        &known_heads,
        &sidecars.quorum_certificates,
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
            AnchorManifest::merge_verified_pair(anchor_id, bundled.as_ref(), stored.as_ref())
                .map_err(|e| FrontendError::from(e.to_string()))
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
    let initial_offenders = state.with_session_required(
        session,
        "Wallet session changed before pre-commit L2 dispatch",
        |service| state.get_or_load_server_offender_list(service, password),
    )?;
    crate::intent_reconciliation::filter_offender_servers_from_chunks(
        &mut request_chunks,
        &initial_offenders,
    );
    let mut dispatch = if request_chunks.is_empty() {
        crate::gateway_resolver::CommitteeDispatchResult::default()
    } else {
        let mut d = crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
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
                &mut d,
                || {
                    super::dispatch::build_checkout_hop0_catchup(
                        state,
                        session,
                        voucher,
                        opened_bundle,
                        anchor_id,
                        manifest,
                        *pow_base_bits,
                    )
                },
            )
            .await;
        }
        d
    };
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
        let (fresh_lifecycle, latest_offenders) = state.with_session_required(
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
                let lc = state
                    .get_or_load_internal_lifecycle(service, password)
                    .map_err(FrontendError::from)?;
                let off = state.get_or_load_server_offender_list(service, password)?;
                Ok((lc, off))
            },
        )?;
        *active_lifecycle = fresh_lifecycle;
        let equiv_locks: HashSet<LockPubKey> = all_equiv_proofs
            .iter()
            .map(|p| p.receipt_a.lock_pub)
            .collect();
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
            crate::intent_reconciliation::filter_offender_servers_from_chunks(
                &mut request_chunks,
                &latest_offenders,
            );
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
                            super::dispatch::build_checkout_hop0_catchup(
                                state,
                                session,
                                voucher,
                                opened_bundle,
                                anchor_id,
                                manifest,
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
            } else {
                dispatch = crate::gateway_resolver::CommitteeDispatchResult::default();
            }
        } else {
            let pending_retry_pubs: HashSet<LockPubKey> = dispatch
                .pending_retries
                .iter()
                .map(|(s, _)| s.lock_pub)
                .collect();
            let mut retried_pubs = upgrade.relocated_lock_pubs.clone();
            retried_pubs.extend(pending_retry_pubs);
            retried_pubs.retain(|lp| !equiv_locks.contains(lp));
            let mut retry_chunks: Vec<PrecommitRequestChunk> = request_chunks
                .iter()
                .map(|wave| {
                    wave.iter()
                        .filter(|(s, _)| retried_pubs.contains(&s.lock_pub))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .filter(|wave| !wave.is_empty())
                .collect();
            crate::intent_reconciliation::filter_offender_servers_from_chunks(
                &mut retry_chunks,
                &latest_offenders,
            );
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
                            super::dispatch::build_checkout_hop0_catchup(
                                state,
                                session,
                                voucher,
                                opened_bundle,
                                anchor_id,
                                manifest,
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
    entries: &[LockEntry],
    all_competing_entries: &[LockEntry],
) -> Vec<(LockEntry, u32)> {
    // Law 2 (#2b + B1): Tier-1 causal verification before AEAD decryption, including
    // sender-signed same-child_lock variants with differing entry_hash.
    let mut verified_conflicts: Vec<(LockEntry, u32)> = Vec::new();
    for ce in all_competing_entries {
        let expected_local_eh = entries
            .iter()
            .find(|e| e.slot == ce.slot)
            .and_then(|e| e.entry_hash().ok());
        let is_valid_conflict = voucher.transactions.iter().any(|hop_tx| {
            let Ok(ds_tag) = l2_gateway::derive_challenge_tag_bytes(hop_tx) else {
                return false;
            };
            if human_money_core::humoco_proto::derive_slot(anchor_id, &ds_tag) != ce.slot {
                return false;
            }
            l2_gateway::verify_competing_causal_conflict(
                anchor_id,
                &ds_tag,
                ce,
                voucher,
                expected_local_eh.as_ref(),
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
            if entries.is_empty() {
                return VoucherPrecommitState::Unsettled(format!(
                    "PoST L2 verification missing target LockEntry for voucher {}",
                    voucher.voucher_id
                ));
            }
            let admin_by_lock: HashMap<LockPubKey, [u8; 32]> = manifest
                .servers
                .iter()
                .map(|s| (s.lock_pub, s.admin_pub))
                .collect();
            let entry_slots: HashSet<[u8; 32]> = entries.iter().map(|e| e.slot).collect();
            let is_valid_active_receipt =
                |r: &human_money_core::humoco_proto::types::LockReceipt| {
                    committee.contains(&r.lock_pub)
                        && !crate::l2_lifecycle::is_server_key_revoked(
                            offenders,
                            &r.lock_pub,
                            admin_by_lock.get(&r.lock_pub),
                        )
                        && r.bucket
                            == human_money_core::humoco_proto::derive_bucket(anchor_id, &r.lock_pub)
                        && &r.recipient_nonce == expected_nonce
                        && r.retain_until_quarter == manifest.retain_until_quarter
                        && r.manifest_revision == manifest.revision
                        && init_deletable_at_ms.is_none_or(|del_ms| {
                            human_money_core::humoco_proto::retention_covers(
                                del_ms,
                                r.retain_until_quarter,
                            )
                        })
                        && r.verify_signature()
                };

            // Fail closed if any active non-revoked committee server reported a valid ConflictSeen
            // on either the target entry or any unconfirmed ancestor entry in the batch.
            if receipts.iter().any(|r| {
                matches!(
                    r.kind,
                    human_money_core::humoco_proto::types::LockReceiptKind::ConflictSeen
                ) && entry_slots.contains(&r.slot)
                    && is_valid_active_receipt(r)
            }) {
                return VoucherPrecommitState::Unsettled(format!(
                    "PoST L2 committee reported unverified ConflictSeen for voucher {}",
                    voucher.voucher_id
                ));
            }

            // Law 2: verify active-revision quorum with exact entry_hash on EVERY hop 0..=k
            // (using fresh receipts or already-cached active-revision QCs for ancestors, and
            // fresh nonce-bound receipts for the terminal target hop).
            let target_idx = entries.len() - 1;
            let mut verified_hop_qcs: Vec<human_money_core::humoco_proto::types::QuorumCertificate> =
                Vec::with_capacity(entries.len());
            for (idx, hop_entry) in entries.iter().enumerate() {
                let is_target = idx == target_idx;
                let Ok(hop_entry_hash) = hop_entry.entry_hash() else {
                    return VoucherPrecommitState::Unsettled(format!(
                        "PoST L2 hop {} LockEntry hash invalid for voucher {}",
                        idx, voucher.voucher_id
                    ));
                };
                let mut valid_hop_receipts = Vec::new();
                let mut seen_pubs = HashSet::new();
                for r in receipts {
                    if matches!(
                        r.kind,
                        human_money_core::humoco_proto::types::LockReceiptKind::FirstWrite
                    ) && r.slot == hop_entry.slot
                        && r.child_lock == hop_entry.child_lock
                        && r.entry_hash == hop_entry_hash
                        && is_valid_active_receipt(r)
                        && seen_pubs.insert(r.lock_pub)
                    {
                        valid_hop_receipts.push(r.clone());
                    }
                }
                if !is_target {
                    for qc in voucher_qcs.iter() {
                        if qc.slot == hop_entry.slot
                            && qc.child_lock == hop_entry.child_lock
                            && qc.manifest_revision().ok() == Some(manifest.revision)
                        {
                            for r in &qc.receipts {
                                if matches!(
                                    r.kind,
                                    human_money_core::humoco_proto::types::LockReceiptKind::FirstWrite
                                ) && r.slot == hop_entry.slot
                                    && r.child_lock == hop_entry.child_lock
                                    && r.entry_hash == hop_entry_hash
                                    && committee.contains(&r.lock_pub)
                                    && !crate::l2_lifecycle::is_server_key_revoked(
                                        offenders,
                                        &r.lock_pub,
                                        admin_by_lock.get(&r.lock_pub),
                                    )
                                    && r.bucket
                                        == human_money_core::humoco_proto::derive_bucket(
                                            anchor_id,
                                            &r.lock_pub,
                                        )
                                    && r.recipient_nonce != [0u8; 32]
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
                                    valid_hop_receipts.push(r.clone());
                                }
                            }
                        }
                    }
                }
                let hop_qc = human_money_core::humoco_proto::types::QuorumCertificate {
                    slot: hop_entry.slot,
                    child_lock: hop_entry.child_lock,
                    receipts: valid_hop_receipts,
                };
                if hop_qc
                    .verify_with_anchor_and_revision(
                        &committee,
                        anchor_id,
                        manifest.retain_until_quarter,
                        manifest.revision,
                    )
                    .is_err()
                {
                    return VoucherPrecommitState::Unsettled(format!(
                        "PoST L2 committee verification incomplete on hop {} for voucher {} (threshold Q={})",
                        idx, voucher.voucher_id, manifest.threshold
                    ));
                }
                verified_hop_qcs.push(hop_qc);
            }

            // Merge terminal hop QC FIRST so prefix enrichment can never evict it at the 257-QC cap.
            if let Some(target_qc) = verified_hop_qcs.last() {
                if let Err(e) = l2_gateway::merge_quorum_certificates(
                    voucher_qcs,
                    &target_qc.receipts,
                    manifest,
                    anchor_id,
                    Some(&entry_slots),
                    human_money_core::services::bundle_processor::MAX_QUORUM_CERTIFICATES_PER_VOUCHER,
                ) {
                    return VoucherPrecommitState::Unsettled(format!(
                        "Failed to merge target L2 QC for voucher {}: {}",
                        voucher.voucher_id, e
                    ));
                }
            }
            for anc_qc in &verified_hop_qcs[..verified_hop_qcs.len() - 1] {
                let _ = l2_gateway::merge_quorum_certificates(
                    voucher_qcs,
                    &anc_qc.receipts,
                    manifest,
                    anchor_id,
                    Some(&entry_slots),
                    human_money_core::services::bundle_processor::MAX_QUORUM_CERTIFICATES_PER_VOUCHER,
                );
            }

            VoucherPrecommitState::CleanQuorum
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

    let (security_policy, mut active_lifecycle) = state.with_session_required(
        session,
        "Wallet session changed before pre-commit L2 verification",
        |service| {
            let sp = state
                .get_or_load_security_policy(service, password)
                .map_err(FrontendError::from)?;
            let lc = state
                .get_or_load_internal_lifecycle(service, password)
                .map_err(FrontendError::from)?;
            Ok((sp, lc))
        },
    )?;
    let client = sync_client::create_sync_http_client();

    let mut quorum_certificates: Vec<(
        String,
        Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
    )> = Vec::new();
    let mut green_checkouts: Vec<OwnedGreenCheckout> = Vec::new();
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
        if is_creator_redeem && voucher.is_past_courtesy_redeem_grace(None) {
            return Err(FrontendError::from(human_money_core::Error::Validation(
                human_money_core::error::ValidationError::VoucherExpired {
                    valid_until: voucher.valid_until.clone(),
                    tx_time: voucher
                        .transactions
                        .last()
                        .map(|t| t.t_time.clone())
                        .unwrap_or_default(),
                },
            )));
        }
        let now_ms = super::now().unwrap_or(0);
        if is_creator_redeem
            && l2_gateway::is_past_l2_retention_ms(voucher, Some(&manifest), now_ms).unwrap_or(true)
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

        let (voucher_state, voucher_receipts, voucher_offenders) = if entries.is_empty() {
            (
                VoucherPrecommitState::CleanQuorum,
                Vec::new(),
                humoco_wot::ServerOffenderList::default(),
            )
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
                (
                    VoucherPrecommitState::CleanQuorum,
                    evidence.dispatch.receipts,
                    humoco_wot::ServerOffenderList::default(),
                )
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
                    &entries,
                    &evidence.all_competing_entries,
                );

                let st = classify_precommit_voucher_state(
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
                );
                (st, evidence.dispatch.receipts, offenders)
            }
        };

        let tip_t_id = voucher
            .transactions
            .last()
            .map(|t| t.t_id.clone())
            .unwrap_or_default();
        match voucher_state {
            VoucherPrecommitState::CleanQuorum => {
                if !init_t_id.is_empty() && !tip_t_id.is_empty() && !entries.is_empty() {
                    let mut receipts_for_green = voucher_receipts;
                    let tip_slot = entries.last().map(|e| e.slot);
                    for qc in &voucher_qcs {
                        if Some(qc.slot) != tip_slot {
                            receipts_for_green.extend(qc.receipts.iter().cloned());
                        }
                    }
                    let trusted_guarantor_ids =
                        super::trusted_keys::resolve_trusted_guarantor_ids(
                            state, session, voucher,
                        )?;
                    let (mut base_trusted, mut pinned_creator) =
                        super::trusted_keys::resolve_trusted_lock_keys(
                            state,
                            session,
                            &security_policy,
                            &active_lifecycle,
                            &client,
                            voucher.creator_profile.id.as_deref(),
                            Some(&manifest),
                            password,
                        )
                        .await?;
                    let admin_by_lock: HashMap<LockPubKey, [u8; 32]> = manifest
                        .servers
                        .iter()
                        .map(|s| (s.lock_pub, s.admin_pub))
                        .collect();
                    let not_revoked = |pk: &LockPubKey| {
                        !crate::l2_lifecycle::is_server_key_revoked(
                            &voucher_offenders,
                            pk,
                            admin_by_lock.get(pk),
                        )
                    };
                    base_trusted.retain(not_revoked);
                    pinned_creator.retain(not_revoked);
                    green_checkouts.push(OwnedGreenCheckout {
                        voucher_init_t_id: init_t_id.clone(),
                        voucher_tip_t_id: tip_t_id,
                        manifest,
                        expected_recipient_nonce: expected_nonce,
                        receipts: receipts_for_green,
                        base_trusted_servers: base_trusted,
                        independently_pinned_creator_keys: pinned_creator,
                        trusted_guarantor_ids,
                    });
                }
            }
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
        green_checkouts,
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
        && !voucher.is_past_courtesy_redeem_grace(None)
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

    struct PrecommitConflictFixture {
        anchor_id: [u8; 32],
        manifest: AnchorManifest,
        entries: Vec<LockEntry>,
        nonce: [u8; 32],
        r_anc_s1: human_money_core::humoco_proto::types::LockReceipt,
        r_anc_s2: human_money_core::humoco_proto::types::LockReceipt,
        r_ok_s1: human_money_core::humoco_proto::types::LockReceipt,
        r_ok_s2: human_money_core::humoco_proto::types::LockReceipt,
        r_conflict_s3: human_money_core::humoco_proto::types::LockReceipt,
    }

    fn make_precommit_conflict_fixture() -> PrecommitConflictFixture {
        use ed25519_dalek::Signer;
        let s1_sk = SigningKey::from_bytes(&[81u8; 32]);
        let s2_sk = SigningKey::from_bytes(&[82u8; 32]);
        let s3_sk = SigningKey::from_bytes(&[83u8; 32]);
        let retain_q = encode_quarter(2035, 4).unwrap();
        let manifest = AnchorManifest {
            revision: 1,
            threshold: 2,
            servers: vec![
                crate::sync_client::signed_server_entry_for_test(
                    "https://s1.example/sync.php",
                    "https://s1.example/d",
                    &s1_sk,
                    s1_sk.verifying_key().to_bytes(),
                    NominatedBy::Creator,
                ),
                crate::sync_client::signed_server_entry_for_test(
                    "https://s2.example/sync.php",
                    "https://s2.example/d",
                    &s2_sk,
                    s2_sk.verifying_key().to_bytes(),
                    NominatedBy::Creator,
                ),
                crate::sync_client::signed_server_entry_for_test(
                    "https://s3.example/sync.php",
                    "https://s3.example/d",
                    &s3_sk,
                    s3_sk.verifying_key().to_bytes(),
                    NominatedBy::Creator,
                ),
            ],
            authority: AnchorAuthority {
                creator_mig_pub: [1u8; 32],
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let anchor_id = manifest.rev1_anchor_id().unwrap();
        let nonce = [0x44; 32];
        let entry_anc = LockEntry {
            slot: [0x10; 32],
            parent_slot: [0u8; 32],
            output_branch: 0,
            depth: 0,
            child_lock: [0x11; 32],
            sender_pubkey: [0x12; 32],
            receiver_pubkey_hash: [0x13; 32],
            change_pubkey_hash: None,
            causal_sig: [0x14; 64],
            root_mig_sig: Some([0x77; 64]),
            encrypted_payload: [0u8; 361],
            pow_nonce: 0,
        };
        let entry_target = LockEntry {
            slot: [0x20; 32],
            parent_slot: [0x10; 32],
            output_branch: 0,
            depth: 1,
            child_lock: [0x21; 32],
            sender_pubkey: [0x22; 32],
            receiver_pubkey_hash: [0x23; 32],
            change_pubkey_hash: None,
            causal_sig: [0x24; 64],
            root_mig_sig: None,
            encrypted_payload: [0u8; 361],
            pow_nonce: 0,
        };
        let mk_first = |sk: &SigningKey, entry: &LockEntry| {
            let lp = sk.verifying_key().to_bytes();
            let mut r = human_money_core::humoco_proto::types::LockReceipt {
                kind: human_money_core::humoco_proto::types::LockReceiptKind::FirstWrite,
                lock_pub: lp,
                bucket: human_money_core::humoco_proto::derive_bucket(&anchor_id, &lp),
                slot: entry.slot,
                child_lock: entry.child_lock,
                entry_hash: entry.entry_hash().unwrap(),
                retain_until_quarter: retain_q,
                manifest_revision: 1,
                write_seq: 1,
                bucket_head: [0x55; 32],
                recipient_nonce: nonce,
                sig: [0; 64],
            };
            r.sig = sk.sign(&r.digest()).to_bytes();
            r
        };
        let r_anc_s1 = mk_first(&s1_sk, &entry_anc);
        let r_anc_s2 = mk_first(&s2_sk, &entry_anc);
        let r_ok_s1 = mk_first(&s1_sk, &entry_target);
        let r_ok_s2 = mk_first(&s2_sk, &entry_target);
        let s3_pub = s3_sk.verifying_key().to_bytes();
        let mut r_conflict_s3 = human_money_core::humoco_proto::types::LockReceipt {
            kind: human_money_core::humoco_proto::types::LockReceiptKind::ConflictSeen,
            lock_pub: s3_pub,
            bucket: human_money_core::humoco_proto::derive_bucket(&anchor_id, &s3_pub),
            slot: entry_anc.slot,
            child_lock: [0x99; 32],
            entry_hash: [0x98; 32],
            retain_until_quarter: retain_q,
            manifest_revision: 1,
            write_seq: 1,
            bucket_head: [0x66; 32],
            recipient_nonce: nonce,
            sig: [0; 64],
        };
        r_conflict_s3.sig = s3_sk.sign(&r_conflict_s3.digest()).to_bytes();
        PrecommitConflictFixture {
            anchor_id,
            manifest,
            entries: vec![entry_anc, entry_target],
            nonce,
            r_anc_s1,
            r_anc_s2,
            r_ok_s1,
            r_ok_s2,
            r_conflict_s3,
        }
    }

    #[test]
    fn verify_precommit_quorum_receipts_rejects_unverified_conflict_seen_despite_target_quorum() {
        let f = make_precommit_conflict_fixture();
        let voucher = Voucher::default();
        let offenders = humoco_wot::ServerOffenderList::default();

        // 0. Law 2 (#1): missing ancestor quorum must NOT reach CleanQuorum even when target reaches 2/3.
        let mut qcs_missing_anc = Vec::new();
        let res_missing_anc = verify_precommit_quorum_receipts(
            &voucher,
            &f.anchor_id,
            &f.manifest,
            &offenders,
            &f.entries,
            &f.nonce,
            &[f.r_ok_s1.clone(), f.r_ok_s2.clone()],
            &mut qcs_missing_anc,
        );
        assert!(matches!(res_missing_anc, VoucherPrecommitState::Unsettled(_)));

        // 1. Positive control: full-chain FirstWrite quorum (2/3 on hop 0 and hop 1) without ConflictSeen succeeds.
        let mut qcs_ok = Vec::new();
        let res_ok = verify_precommit_quorum_receipts(
            &voucher,
            &f.anchor_id,
            &f.manifest,
            &offenders,
            &f.entries,
            &f.nonce,
            &[
                f.r_anc_s1.clone(),
                f.r_anc_s2.clone(),
                f.r_ok_s1.clone(),
                f.r_ok_s2.clone(),
            ],
            &mut qcs_ok,
        );
        assert!(matches!(res_ok, VoucherPrecommitState::CleanQuorum));

        // 2. Signed active-committee ConflictSeen from S3 on ancestor slot aborts fail-closed Unsettled even with full quorum!
        let mut qcs_conflict = Vec::new();
        let res_conflict = verify_precommit_quorum_receipts(
            &voucher,
            &f.anchor_id,
            &f.manifest,
            &offenders,
            &f.entries,
            &f.nonce,
            &[
                f.r_anc_s1.clone(),
                f.r_anc_s2.clone(),
                f.r_ok_s1.clone(),
                f.r_ok_s2.clone(),
                f.r_conflict_s3.clone(),
            ],
            &mut qcs_conflict,
        );
        assert!(
            matches!(res_conflict, VoucherPrecommitState::Unsettled(_)),
            "signed ConflictSeen on ancestor must abort Unsettled even when target reaches quorum, got {:?}",
            res_conflict
        );

        // 3. Forged-signature ConflictSeen must NOT block CleanQuorum.
        let mut forged = f.r_conflict_s3;
        forged.sig = [0xAA; 64];
        let mut qcs_forged = Vec::new();
        let res_forged = verify_precommit_quorum_receipts(
            &voucher,
            &f.anchor_id,
            &f.manifest,
            &offenders,
            &f.entries,
            &f.nonce,
            &[f.r_anc_s1, f.r_anc_s2, f.r_ok_s1, f.r_ok_s2, forged],
            &mut qcs_forged,
        );
        assert!(matches!(res_forged, VoucherPrecommitState::CleanQuorum));
    }

    fn resign_locator(
        mut entry: human_money_core::humoco_proto::ServerEntry,
        admin_sk: &SigningKey,
        write_url: &str,
        read_url: &str,
        issued_at: u64,
    ) -> human_money_core::humoco_proto::ServerEntry {
        use ed25519_dalek::Signer;
        entry.write_url = write_url.to_string();
        entry.read_url = read_url.to_string();
        entry.locator_issued_at = issued_at;
        let msg = human_money_core::humoco_proto::format_lock_delegate_message(
            &entry.admin_pub,
            &entry.lock_pub,
            &entry.write_url,
            &entry.read_url,
            entry.locator_issued_at,
        );
        entry.locator_sig = admin_sk.sign(msg.as_bytes()).to_bytes();
        entry
    }

    fn build_rev2_from_base(
        base: &AnchorManifest,
        anchor_id: [u8; 32],
        creator_mig_sk: &SigningKey,
        sk1: &SigningKey,
        sk2: &SigningKey,
        proposed_at: u64,
    ) -> AnchorManifest {
        use ed25519_dalek::Signer;
        let retain_q = base.retain_until_quarter;
        let mut proposal = human_money_core::humoco_proto::MigrationProposal {
            anchor_id,
            from_rev: 1,
            to_rev: 2,
            new_threshold: 2,
            new_servers: base.servers.clone(),
            retain_until_quarter: retain_q,
            proposed_at,
            initiator: human_money_core::humoco_proto::ProposalInitiator::Creator,
            proposer_sig: [0u8; 64],
            cosigner_cosigs: vec![],
        };
        proposal.proposer_sig = creator_mig_sk
            .sign(&proposal.core_digest().unwrap())
            .to_bytes();
        let imported_state_hash = [0x33u8; 32];
        let prop_hash = proposal.core_digest().unwrap();
        let import_acks: Vec<_> = [sk1, sk2]
            .into_iter()
            .map(|sk| {
                let mut ack = human_money_core::humoco_proto::ImportAck {
                    anchor_id,
                    proposal_hash: prop_hash,
                    to_rev: 2,
                    imported_state_hash,
                    retain_until_quarter: retain_q,
                    lock_pub: sk.verifying_key().to_bytes(),
                    acked_at: proposed_at + 10,
                    sig: [0u8; 64],
                };
                ack.sig = sk.sign(&ack.digest()).to_bytes();
                ack
            })
            .collect();
        let c_digest = human_money_core::humoco_proto::MigrationCert::commit_digest(
            &anchor_id,
            &prop_hash,
            2,
            &imported_state_hash,
        );
        let commit_sigs: Vec<_> = [sk1, sk2]
            .into_iter()
            .map(|sk| human_money_core::humoco_proto::CommitteeSignature {
                lock_pub: sk.verifying_key().to_bytes(),
                committed_at: proposed_at + 20,
                sig: sk.sign(&c_digest).to_bytes(),
            })
            .collect();
        human_money_core::humoco_proto::MigrationCert {
            anchor_id,
            genesis_manifest: Some(Box::new(base.clone())),
            proposal,
            imported_state_hash,
            import_acks,
            commit_sigs,
        }
        .verify_step(&anchor_id, base)
        .unwrap()
        .0
    }

    #[tokio::test]
    async fn resolve_voucher_precommit_manifest_merges_parallel_locators_and_rejects_conflict() {
        let dir = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
            "precommit_manifest_merge",
        ));
        let pw = "pw-precommit-merge";
        let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
            &dir.0,
            &human_money_core::test_utils::ACTORS.alice,
            "Alice",
            pw,
        );
        svc.unlock_session(pw, 300).unwrap();

        let sk1 = SigningKey::from_bytes(&[72u8; 32]);
        let sk2 = SigningKey::from_bytes(&[73u8; 32]);
        let creator_mig_sk = SigningKey::from_bytes(&[74u8; 32]);
        let retain_q = encode_quarter(2035, 4).unwrap();
        let base = AnchorManifest {
            revision: 1,
            threshold: 2,
            servers: vec![
                crate::sync_client::signed_server_entry_for_test(
                    "https://s1-old.example/sync.php",
                    "https://s1-old.example/d",
                    &sk1,
                    sk1.verifying_key().to_bytes(),
                    NominatedBy::Creator,
                ),
                crate::sync_client::signed_server_entry_for_test(
                    "https://s2-old.example/sync.php",
                    "https://s2-old.example/d",
                    &sk2,
                    sk2.verifying_key().to_bytes(),
                    NominatedBy::Creator,
                ),
            ],
            authority: AnchorAuthority {
                creator_mig_pub: creator_mig_sk.verifying_key().to_bytes(),
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let anchor_id = base.rev1_anchor_id().unwrap();
        let mut stored = base.clone();
        stored.servers[0] = resign_locator(
            stored.servers[0].clone(),
            &sk1,
            "https://s1-new.example/sync.php",
            "https://s1-new.example/d",
            1_760_000_500,
        );
        let mut bundled = base.clone();
        bundled.servers[1] = resign_locator(
            bundled.servers[1].clone(),
            &sk2,
            "https://s2-new.example/sync.php",
            "https://s2-new.example/d",
            1_760_000_600,
        );
        svc.update_l2_anchor_manifest(stored, Some(pw)).unwrap();

        let state = AppState::new(svc);
        let session = state.begin_session_op().unwrap();
        let client = reqwest::Client::new();
        let mut opened = human_money_core::models::profile::TransactionBundle {
            schema_version: 1,
            bundle_id: String::new(),
            sender_id: String::new(),
            sender_profile_name: None,
            recipient_id: String::new(),
            vouchers: vec![],
            notes: None,
            timestamp: String::new(),
            sender_signature: String::new(),
            forwarded_fingerprints: vec![],
            quarantine_pairs: vec![],
            wot_sync_json: None,
            contact_card_json: None,
            causal_outputs: Default::default(),
            anchor_manifests: std::collections::BTreeMap::from([(hex::encode(anchor_id), bundled)]),
            genesis_tickets: Default::default(),
            root_mig_sigs: Default::default(),
            quorum_certificates: Default::default(),
        };
        let merged = resolve_voucher_precommit_manifest(
            &state,
            &session,
            &client,
            &opened,
            &Voucher::default(),
            &anchor_id,
            &[],
            Some(pw),
        )
        .await
        .unwrap()
        .expect("merged manifest");
        assert_eq!(
            merged.servers[0].write_url,
            "https://s1-new.example/sync.php"
        );
        assert_eq!(
            merged.servers[1].write_url,
            "https://s2-new.example/sync.php"
        );

        // Conflicting same-revision (rev-2) manifests sharing rev-1 genesis must error fail-closed
        let rev2_local =
            build_rev2_from_base(&base, anchor_id, &creator_mig_sk, &sk1, &sk2, 1_760_050_000);
        let rev2_bundled =
            build_rev2_from_base(&base, anchor_id, &creator_mig_sk, &sk1, &sk2, 1_760_060_000);
        state
            .lock_service()
            .unwrap()
            .update_l2_anchor_manifest(rev2_local, Some(pw))
            .unwrap();
        opened
            .anchor_manifests
            .insert(hex::encode(anchor_id), rev2_bundled);
        let err = resolve_voucher_precommit_manifest(
            &state,
            &session,
            &client,
            &opened,
            &Voucher::default(),
            &anchor_id,
            &[],
            Some(pw),
        )
        .await
        .expect_err("conflicting same-revision manifest must fail");
        assert!(
            err.message.contains("migration_chain fork"),
            "unexpected conflict error: {}",
            err.message
        );
    }
}
