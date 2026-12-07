use super::trusted_keys::{build_receive_payload_and_record, resolve_trusted_lock_keys};
use super::*;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use human_money_core::humoco_proto::{
    crypto::DEFAULT_LOCK_POW_BASE_BITS, manifest::AnchorManifest, types::LockPubKey,
};
use human_money_core::models::layer2_api::{CheckoutReleaseVerdict, L2ProcessingOutcome};
use human_money_core::services::{bundle_processor, l2_gateway};

use crate::{models::FrontendError, settings::InternalLifecycleState, sync_client, AppState};

#[derive(Clone)]
struct PreparedVoucherContext {
    voucher: human_money_core::Voucher,
    anchor_id: [u8; 32],
    guarantor_dids: Vec<String>,
    pow_base_bits: u32,
    context: human_money_core::app_service::checkout::CheckoutChallengeContext,
    request_chunks: Vec<RequestChunk>,
}

struct PreparedCheckoutContext {
    opened_bundle: human_money_core::models::profile::TransactionBundle,
    merchant_id: String,
    security_policy: crate::settings::SecurityPolicy,
    active_lifecycle: InternalLifecycleState,
    client: reqwest::Client,
    vouchers: Vec<PreparedVoucherContext>,
}

type RequestChunk = Vec<(
    human_money_core::humoco_proto::ServerEntry,
    human_money_core::models::layer2_api::SyncLockBatchRequest,
)>;

pub(super) fn build_checkout_hop0_catchup(
    state: &AppState,
    session: &crate::session::SessionToken,
    voucher: &human_money_core::Voucher,
    opened_bundle: &human_money_core::models::profile::TransactionBundle,
    anchor_id: &[u8; 32],
    manifest: &AnchorManifest,
    pow_base_bits: u32,
) -> Option<(
    Vec<String>,
    Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
)> {
    let sidecars = state
        .with_session(session, |service| {
            service
                .with_wallet(|w| {
                    l2_gateway::merge_verified_voucher_l2_sidecars(
                        voucher,
                        anchor_id,
                        manifest,
                        opened_bundle,
                        Some(&w.profile),
                    )
                })
                .map_err(FrontendError::from)
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| {
            l2_gateway::merge_verified_voucher_l2_sidecars(
                voucher,
                anchor_id,
                manifest,
                opened_bundle,
                None,
            )
        });
    let entries = l2_gateway::build_voucher_lock_batch(
        voucher,
        0,
        &sidecars.causal_outputs,
        sidecars.init_mig_sig,
        pow_base_bits,
    )
    .ok()?;
    let mut entries_hex = Vec::with_capacity(entries.len());
    for e in entries {
        entries_hex.push(hex::encode(e.to_wire_bytes().ok()?));
    }
    let active_qcs: Vec<human_money_core::humoco_proto::types::QuorumCertificate> = sidecars
        .quorum_certificates
        .into_iter()
        .filter(|qc| {
            let Ok(rev) = qc.manifest_revision() else {
                return false;
            };
            if rev == manifest.revision {
                true
            } else if rev >= 1 && rev < manifest.revision {
                manifest
                    .committee_for_revision(rev)
                    .is_ok_and(|c| c.threshold >= 2)
            } else {
                false
            }
        })
        .collect();
    Some((entries_hex, active_qcs))
}

enum PreDispatchCheckoutOutcome {
    Early(Box<PurchaseCompletion>),
    Prepared(Box<PreparedCheckoutContext>),
}

struct VoucherDispatchResult {
    voucher: human_money_core::Voucher,
    anchor_id: [u8; 32],
    context: human_money_core::app_service::checkout::CheckoutChallengeContext,
    receipts: Vec<human_money_core::humoco_proto::types::LockReceipt>,
    had_retention_expired: bool,
    pending_retries: Vec<(
        human_money_core::humoco_proto::ServerEntry,
        human_money_core::models::layer2_api::SyncLockBatchRequest,
    )>,
    base_trusted_keys: Vec<LockPubKey>,
    independently_pinned_creator_keys: Vec<LockPubKey>,
    trusted_guarantor_ids: Vec<String>,
}

struct CommitteeCheckoutDispatch {
    active_lifecycle: InternalLifecycleState,
    vouchers: Vec<VoucherDispatchResult>,
    all_receipts: Vec<human_money_core::humoco_proto::types::LockReceipt>,
    base_trusted_keys: Vec<LockPubKey>,
    independently_pinned_creator_keys: Vec<LockPubKey>,
    trusted_guarantor_ids: Vec<String>,
    all_competing_entries: Vec<human_money_core::models::layer2_api::LockEntry>,
    all_receipts_for_equiv: Vec<human_money_core::humoco_proto::types::LockReceipt>,
}

#[allow(clippy::too_many_arguments)]
fn build_uncommitted_receive_completion(
    state: &AppState,
    service: &mut human_money_core::app_service::AppService,
    purchase_id: &str,
    bundle: &[u8],
    standards: &HashMap<String, String>,
    is_replay: bool,
    force_past_l2_retention: bool,
    verdict_fe: crate::models::FrontendCheckoutReleaseVerdict,
    password: Option<&str>,
) -> PurchaseCompletion {
    let receive_payload = build_receive_payload_and_record(
        state,
        service,
        purchase_id,
        bundle,
        standards,
        false,
        is_replay,
        verdict_fe.clone(),
        None,
        force_past_l2_retention,
        password,
    )
    .map(|(p, _)| p)
    .ok();
    PurchaseCompletion {
        purchase_id: purchase_id.to_string(),
        newly_committed: false,
        is_replay,
        verdict: verdict_fe,
        receive_payload,
    }
}

fn try_replay_completed_purchase(
    state: &AppState,
    session: &crate::session::SessionToken,
    purchase_id: &str,
    bundle: &[u8],
    standards: &HashMap<String, String>,
    password: Option<&str>,
) -> Result<Option<PurchaseCompletion>, FrontendError> {
    let mut service = state.lock_service()?;
    if !state.is_session_current(session, &service) {
        return Err(fail("Wallet session changed before checkout"));
    }
    let Some(completion) = service
        .replay_checkout_purchase(purchase_id, bundle)
        .map_err(FrontendError::from)?
    else {
        return Ok(None);
    };

    let mut verdict_fe: crate::models::FrontendCheckoutReleaseVerdict = completion.verdict.into();
    if let Ok(Ok(b)) = service
        .with_wallet_and_identity(|_, id| bundle_processor::open_and_verify_bundle(id, bundle))
    {
        if let Some(aid) = b.vouchers.first().and_then(|v| v.layer2_anchor) {
            let ahex = hex::encode(aid);
            let _ = service.with_wallet(|w| {
                if let Some(m) = w.profile.l2_anchor_manifests.get(&ahex) {
                    verdict_fe.reduced_guarantor_protection =
                        m.has_reduced_cosigner_protection().unwrap_or(false);
                    verdict_fe.manifest_revision = Some(m.revision);
                }
            });
        }
    }

    let replay_l2_quorum = if verdict_fe.outcome == "Confirmed" {
        service
            .with_wallet_and_identity(|w, id| {
                let b = bundle_processor::open_and_verify_bundle(id, bundle).ok()?;
                let aid = b.vouchers.first()?.layer2_anchor?;
                let manifest = w.profile.l2_anchor_manifests.get(&hex::encode(aid))?;
                Some(crate::models::FrontendL2QuorumDto {
                    status: "final".to_string(),
                    signer_count: Some(manifest.threshold as usize),
                    active_nodes_count: Some(manifest.servers.len()),
                    details: None,
                })
            })
            .ok()
            .flatten()
    } else {
        None
    };

    let (receive_payload, replay_record_opt) = build_receive_payload_and_record(
        state,
        &mut service,
        purchase_id,
        bundle,
        standards,
        false,
        true,
        verdict_fe.clone(),
        replay_l2_quorum,
        false,
        password,
    )
    .map(|(payload, rec)| (Some(payload), rec))
    .unwrap_or((None, None));
    if let Some(rec) = replay_record_opt {
        let history = state
            .load_history_from_disk(&mut service, password)
            .map_err(FrontendError::from)?;
        let already_recorded = !rec.bundle_id.is_empty()
            && history
                .iter()
                .any(|r| r.bundle_id == rec.bundle_id && r.direction == rec.direction);
        if !already_recorded {
            state
                .append_to_history(&mut service, rec, password)
                .map_err(FrontendError::from)?;
        }
    }

    Ok(Some(PurchaseCompletion {
        purchase_id: completion.purchase_id,
        newly_committed: completion.newly_committed,
        is_replay: true,
        verdict: verdict_fe,
        receive_payload,
    }))
}

async fn prepare_checkout_bundle_requests(
    state: &AppState,
    session: &crate::session::SessionToken,
    purchase_id: &str,
    bundle: &[u8],
    standards: &HashMap<String, String>,
    password: Option<&str>,
) -> Result<PreDispatchCheckoutOutcome, FrontendError> {
    // 2. Decrypt & inspect bundle to check replay history and N = 0 offline-only vs anchored vouchers
    let (opened_bundle, merchant_id, already_in_history) = state.with_session_required(
        session,
        "Wallet session changed during checkout",
        |service| {
            service
                .with_wallet_and_identity(|wallet, identity| {
                    let parsed = bundle_processor::open_and_verify_bundle(identity, bundle)?;
                    let in_history = wallet
                        .bundle_meta_store
                        .history
                        .contains_key(&parsed.bundle_id);
                    Ok::<_, human_money_core::Error>((
                        parsed,
                        wallet.get_user_id().to_string(),
                        in_history,
                    ))
                })
                .map_err(FrontendError::from)?
                .map_err(FrontendError::from)
        },
    )?;

    if already_in_history {
        let completion = state.with_session_required(
            session,
            "Wallet session changed during checkout",
            |service| {
                let any_quarantined = service
                    .with_wallet(|wallet| {
                        opened_bundle.vouchers.iter().any(|v| {
                            human_money_core::wallet::Wallet::calculate_local_instance_id(
                                v,
                                &merchant_id,
                            )
                            .ok()
                            .and_then(|lid| wallet.voucher_store.vouchers.get(&lid))
                            .is_some_and(|inst| {
                                matches!(
                                    inst.status,
                                    human_money_core::VoucherStatus::Quarantined { .. }
                                )
                            })
                        })
                    })
                    .map_err(FrontendError::from)?;
                let (conflict_summaries, _) =
                    crate::services::transfer_service::filter_conflicts_for_received_vouchers(
                        service,
                        &opened_bundle.vouchers,
                    )?;
                let replay_outcome = if any_quarantined || !conflict_summaries.is_empty() {
                    L2ProcessingOutcome::Quarantined {
                        reason: "BundleAlreadyProcessedQuarantined".to_string(),
                    }
                } else if opened_bundle
                    .vouchers
                    .iter()
                    .all(|v| v.layer2_anchor.is_none())
                {
                    L2ProcessingOutcome::OfflineOnly
                } else {
                    L2ProcessingOutcome::Yellow {
                        reason: "BundleAlreadyProcessedReplay".to_string(),
                    }
                };
                let verdict_fe: crate::models::FrontendCheckoutReleaseVerdict =
                    CheckoutReleaseVerdict::new(replay_outcome, false).into();
                Ok(build_uncommitted_receive_completion(
                    state,
                    service,
                    purchase_id,
                    bundle,
                    standards,
                    true,
                    false,
                    verdict_fe,
                    password,
                ))
            },
        )?;
        return Ok(PreDispatchCheckoutOutcome::Early(Box::new(completion)));
    }

    if opened_bundle.vouchers.is_empty() {
        return Err(fail("Transaction bundle contains no vouchers"));
    }
    if opened_bundle
        .vouchers
        .iter()
        .all(|v| v.layer2_anchor.is_none())
    {
        let verdict_fe: crate::models::FrontendCheckoutReleaseVerdict =
            CheckoutReleaseVerdict::new(L2ProcessingOutcome::OfflineOnly, false).into();
        let completion = state.with_session_required(
            session,
            "Wallet session changed during checkout",
            |service| {
                Ok(build_uncommitted_receive_completion(
                    state,
                    service,
                    purchase_id,
                    bundle,
                    standards,
                    false,
                    false,
                    verdict_fe,
                    password,
                ))
            },
        )?;
        return Ok(PreDispatchCheckoutOutcome::Early(Box::new(completion)));
    }

    if opened_bundle
        .vouchers
        .iter()
        .any(|v| v.layer2_anchor.is_none())
    {
        let verdict_fe: crate::models::FrontendCheckoutReleaseVerdict =
            CheckoutReleaseVerdict::new(
                L2ProcessingOutcome::Yellow {
                    reason: "MultiVoucherManualApproval".to_string(),
                },
                false,
            )
            .into();
        let completion = state.with_session_required(
            session,
            "Wallet session changed during checkout",
            |service| {
                Ok(build_uncommitted_receive_completion(
                    state,
                    service,
                    purchase_id,
                    bundle,
                    standards,
                    false,
                    false,
                    verdict_fe,
                    password,
                ))
            },
        )?;
        return Ok(PreDispatchCheckoutOutcome::Early(Box::new(completion)));
    }

    let (security_policy, active_lifecycle) = state.with_session_required(
        session,
        "Wallet session changed during checkout",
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

    // 3. Phase-B creator courtesy `redeem` check BEFORE opening L2 checkout / server roundtrip.
    // Mixed [410, active] creator redeem bundles return `Yellow:MultiVoucherManualApproval`;
    // all-past-retention bundles return `Yellow:PastL2RetentionNeedsManualApproval`.
    let past_retention_reason = state.with_session_required(
        session,
        "Wallet session changed during checkout",
        |service| {
            let current_ms = now()?;
            let mut past_count = 0usize;
            for voucher in &opened_bundle.vouchers {
                let anchor_id = voucher
                    .layer2_anchor
                    .ok_or_else(|| fail("Anchored voucher missing layer2_anchor"))?;
                let anchor_hex = hex::encode(anchor_id);
                let stored_manifest = service
                    .with_wallet(|w| w.profile.l2_anchor_manifests.get(&anchor_hex).cloned())
                    .map_err(FrontendError::from)?;
                let manifest_opt = AnchorManifest::merge_verified_pair(
                    &anchor_id,
                    opened_bundle.anchor_manifest_for(&anchor_id),
                    stored_manifest.as_ref(),
                )
                .map_err(|e| FrontendError::from(e.to_string()))?;
                let is_creator_redeem =
                    l2_gateway::is_creator_redeem_for_recipient(voucher, &merchant_id);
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
                if is_creator_redeem
                    && l2_gateway::is_past_l2_retention_ms(
                        voucher,
                        manifest_opt.as_ref(),
                        current_ms,
                    )
                    .unwrap_or(true)
                {
                    past_count += 1;
                }
            }
            if past_count == 0 {
                return Ok(None);
            }
            let reason = if past_count == opened_bundle.vouchers.len() {
                "PastL2RetentionNeedsManualApproval"
            } else {
                "MultiVoucherManualApproval"
            };
            let verdict_fe: crate::models::FrontendCheckoutReleaseVerdict =
                CheckoutReleaseVerdict::new(
                    L2ProcessingOutcome::Yellow {
                        reason: reason.to_string(),
                    },
                    false,
                )
                .into();
            Ok(Some(build_uncommitted_receive_completion(
                state,
                service,
                purchase_id,
                bundle,
                standards,
                false,
                true,
                verdict_fe,
                password,
            )))
        },
    )?;
    if let Some(early_completion) = past_retention_reason {
        return Ok(PreDispatchCheckoutOutcome::Early(Box::new(
            early_completion,
        )));
    }

    let load_heads_and_pow = |service: &mut human_money_core::app_service::AppService| {
        let mut heads_by_anchor = HashMap::new();
        let mut pow_by_anchor = HashMap::new();
        for voucher in &opened_bundle.vouchers {
            let aid = voucher
                .layer2_anchor
                .ok_or_else(|| fail("Anchored voucher missing layer2_anchor"))?;
            if let std::collections::hash_map::Entry::Vacant(e) = heads_by_anchor.entry(aid) {
                e.insert(crate::state::load_known_head_receipts_for_anchor(
                    service, &aid, password,
                )?);
            }
            pow_by_anchor.entry(aid).or_insert_with(|| {
                opened_bundle
                    .anchor_manifest_for(&aid)
                    .map(|m| {
                        crate::services::common::max_pow_base_bits_for_servers(
                            &active_lifecycle,
                            m.servers.iter().map(|s| s.lock_pub),
                        )
                    })
                    .unwrap_or(DEFAULT_LOCK_POW_BASE_BITS)
            });
        }
        Ok::<_, FrontendError>((heads_by_anchor, pow_by_anchor))
    };

    let (first_prepare, mut pow_by_anchor) = state.with_session_required(
        session,
        "Wallet session changed during checkout",
        |service| {
            let (heads_by_anchor, pow_by_anchor) = load_heads_and_pow(service)?;
            let max_pow = pow_by_anchor
                .values()
                .copied()
                .max()
                .unwrap_or(DEFAULT_LOCK_POW_BASE_BITS);
            Ok((
                service.prepare_multi_checkout_request_chunks(
                    purchase_id,
                    bundle,
                    max_pow,
                    now()?,
                    &heads_by_anchor,
                    password,
                ),
                pow_by_anchor,
            ))
        },
    )?;

    let prepared_pairs = match first_prepare {
        Ok(pairs) => pairs,
        Err(_) => {
            let mut discovered_anchors = HashSet::new();
            for voucher in &opened_bundle.vouchers {
                let anchor_id = voucher.layer2_anchor.expect("checked anchored");
                if !discovered_anchors.insert(anchor_id) {
                    continue;
                }
                let guarantor_dids: Vec<String> = voucher
                    .signatures
                    .iter()
                    .filter(|s| s.role.eq_ignore_ascii_case("guarantor"))
                    .map(|s| s.signer_id.clone())
                    .collect();
                if let Some(m) = crate::l2_lifecycle::discover_anchor_manifest(
                    state,
                    session,
                    &client,
                    &anchor_id,
                    voucher.creator_profile.id.as_deref(),
                    &guarantor_dids,
                    password,
                )
                .await?
                {
                    let extra_pow = crate::services::common::max_pow_base_bits_for_servers(
                        &active_lifecycle,
                        m.servers.iter().map(|s| s.lock_pub),
                    );
                    let cur = pow_by_anchor
                        .entry(anchor_id)
                        .or_insert(DEFAULT_LOCK_POW_BASE_BITS);
                    *cur = (*cur).max(extra_pow);
                }
            }
            let max_pow = pow_by_anchor
                .values()
                .copied()
                .max()
                .unwrap_or(DEFAULT_LOCK_POW_BASE_BITS);
            let retry_res = state.with_session_required(
                session,
                "Wallet changed during checkout",
                |service| {
                    let (heads_by_anchor, _) = load_heads_and_pow(service)?;
                    let all_have_manifest = opened_bundle.vouchers.iter().all(|v| {
                        let aid = v.layer2_anchor.expect("checked anchored");
                        let ahex = hex::encode(aid);
                        service
                            .with_wallet(|w| w.profile.l2_anchor_manifests.contains_key(&ahex))
                            .unwrap_or(false)
                            || opened_bundle.anchor_manifest_for(&aid).is_some()
                    });
                    match service.prepare_multi_checkout_request_chunks(
                        purchase_id,
                        bundle,
                        max_pow,
                        now()?,
                        &heads_by_anchor,
                        password,
                    ) {
                        Ok(pairs) => Ok(Ok(pairs)),
                        Err(e) if !all_have_manifest => Ok(Err(e)),
                        Err(e) => Err(FrontendError::from(e)),
                    }
                },
            )?;
            match retry_res {
                Ok(pairs) => pairs,
                Err(prep_err) => {
                    log::warn!(
                        "Checkout manifest unavailable after discovery (offline/unreachable): {}",
                        prep_err
                    );
                    let verdict_fe: crate::models::FrontendCheckoutReleaseVerdict =
                        CheckoutReleaseVerdict::new(
                            L2ProcessingOutcome::Yellow {
                                reason: "Protection committee manifest unavailable (offline/unreachable); manual trust approval required".to_string(),
                            },
                            false,
                        )
                        .into();
                    let completion = state.with_session_required(
                        session,
                        "Wallet session changed during checkout",
                        |service| {
                            Ok(build_uncommitted_receive_completion(
                                state,
                                service,
                                purchase_id,
                                bundle,
                                standards,
                                false,
                                false,
                                verdict_fe,
                                password,
                            ))
                        },
                    )?;
                    return Ok(PreDispatchCheckoutOutcome::Early(Box::new(completion)));
                }
            }
        }
    };

    let vouchers = opened_bundle
        .vouchers
        .iter()
        .zip(prepared_pairs.into_iter())
        .map(|(voucher, (context, request_chunks))| {
            let anchor_id = context.anchor_id;
            let guarantor_dids: Vec<String> = voucher
                .signatures
                .iter()
                .filter(|s| s.role.eq_ignore_ascii_case("guarantor"))
                .map(|s| s.signer_id.clone())
                .collect();
            let pow_base_bits = pow_by_anchor
                .get(&anchor_id)
                .copied()
                .unwrap_or(DEFAULT_LOCK_POW_BASE_BITS);
            PreparedVoucherContext {
                voucher: voucher.clone(),
                anchor_id,
                guarantor_dids,
                pow_base_bits,
                context,
                request_chunks,
            }
        })
        .collect();

    Ok(PreDispatchCheckoutOutcome::Prepared(Box::new(
        PreparedCheckoutContext {
            opened_bundle,
            merchant_id,
            security_policy,
            active_lifecycle,
            client,
            vouchers,
        },
    )))
}

async fn dispatch_checkout_with_upgrade_and_equivocation(
    state: &AppState,
    session: &crate::session::SessionToken,
    purchase_id: &str,
    bundle: &[u8],
    prep: PreparedCheckoutContext,
    password: Option<&str>,
) -> Result<CommitteeCheckoutDispatch, FrontendError> {
    let PreparedCheckoutContext {
        opened_bundle,
        security_policy,
        mut active_lifecycle,
        client,
        vouchers,
        ..
    } = prep;

    let mut all_competing_entries = Vec::new();
    let mut all_receipts_for_equiv = Vec::new();
    let mut all_equiv_proofs = Vec::new();
    for qc in &opened_bundle.quorum_certificates {
        all_receipts_for_equiv.extend(qc.receipts.iter().cloned());
    }
    let mut results: Vec<VoucherDispatchResult> = Vec::with_capacity(vouchers.len());
    let mut pending_upgrades_by_anchor: HashMap<[u8; 32], u32> = HashMap::new();

    for (v_idx, mut item) in vouchers.into_iter().enumerate() {
        if let Some(&upgraded_pow) = pending_upgrades_by_anchor.get(&item.anchor_id) {
            item.pow_base_bits = item.pow_base_bits.max(upgraded_pow);
            state.with_session_required(session, "Wallet changed during checkout", |service| {
                let mut heads = HashMap::new();
                heads.insert(
                    item.anchor_id,
                    crate::state::load_known_head_receipts_for_anchor(
                        service,
                        &item.anchor_id,
                        password,
                    )?,
                );
                let mut pairs = service
                    .prepare_multi_checkout_request_chunks(
                        purchase_id,
                        bundle,
                        item.pow_base_bits,
                        now()?,
                        &heads,
                        password,
                    )
                    .map_err(FrontendError::from)?;
                if let Some((ctx, chunks)) = pairs.get_mut(v_idx) {
                    item.context = ctx.clone();
                    item.request_chunks = std::mem::take(chunks);
                }
                Ok(())
            })?;
        }

        let trusted_guarantor_ids = crate::checkout::trusted_keys::resolve_trusted_guarantor_ids(
            state,
            session,
            &item.voucher,
        )?;
        let (mut base_trusted_keys, mut independently_pinned_creator_keys) =
            resolve_trusted_lock_keys(
                state,
                session,
                &security_policy,
                &active_lifecycle,
                &client,
                item.voucher.creator_profile.id.as_deref(),
                Some(&item.context.manifest),
                password,
            )
            .await?;

        let initial_offenders = state.with_session_required(
            session,
            "Wallet changed before checkout dispatch",
            |service| state.get_or_load_server_offender_list(service, password),
        )?;
        crate::intent_reconciliation::filter_offender_servers_from_chunks(
            &mut item.request_chunks,
            &initial_offenders,
        );
        let mut dispatch = if item.request_chunks.is_empty() {
            crate::gateway_resolver::CommitteeDispatchResult::default()
        } else {
            let mut d = crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                &client,
                &item.request_chunks,
                CHECKOUT_BATCH_TIMEOUT,
                &active_lifecycle.l2_probe_cache,
            )
            .await;
            if let Some(wave0) = item.request_chunks.first() {
                crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                    &client,
                    CHECKOUT_BATCH_TIMEOUT,
                    &active_lifecycle.l2_probe_cache,
                    wave0,
                    &mut d,
                    || {
                        build_checkout_hop0_catchup(
                            state,
                            session,
                            &item.voucher,
                            &opened_bundle,
                            &item.anchor_id,
                            &item.context.manifest,
                            item.pow_base_bits,
                        )
                    },
                )
                .await;
            }
            d
        };
        all_competing_entries.extend(dispatch.competing_entries.iter().cloned());
        all_receipts_for_equiv.extend(dispatch.receipts.iter().cloned());
        all_equiv_proofs.extend(dispatch.equivocation_proofs.iter().cloned());

        let upgrade = resolve_manifest_upgrade_after_dispatch(
            state,
            session,
            &client,
            &item.anchor_id,
            item.voucher.creator_profile.id.as_deref(),
            &item.guarantor_dids,
            &active_lifecycle,
            &item.context.manifest,
            &dispatch,
            password,
        )
        .await?;
        if upgrade.upgraded_manifest.is_some() || upgrade.relocated {
            let upgraded = upgrade.upgraded_manifest.is_some();
            let (fresh_lifecycle, latest_offenders) = state.with_session_required(
                session,
                "Wallet changed during checkout",
                |service| {
                    let off = state.get_or_load_server_offender_list(service, password)?;
                    if let Some((newer_manifest, upgraded_pow_bits)) = upgrade.upgraded_manifest {
                        item.pow_base_bits = item.pow_base_bits.max(upgraded_pow_bits);
                        pending_upgrades_by_anchor.insert(item.anchor_id, item.pow_base_bits);
                        service
                            .update_l2_anchor_manifest(newer_manifest, password)
                            .map_err(FrontendError::from)?;
                        let mut heads = HashMap::new();
                        heads.insert(
                            item.anchor_id,
                            crate::state::load_known_head_receipts_for_anchor(
                                service,
                                &item.anchor_id,
                                password,
                            )?,
                        );
                        let mut pairs = service
                            .prepare_multi_checkout_request_chunks(
                                purchase_id,
                                bundle,
                                item.pow_base_bits,
                                now()?,
                                &heads,
                                password,
                            )
                            .map_err(FrontendError::from)?;
                        if let Some((ctx, chunks)) = pairs.get_mut(v_idx) {
                            item.context = ctx.clone();
                            item.request_chunks = std::mem::take(chunks);
                        }
                        crate::intent_reconciliation::filter_offender_servers_from_chunks(
                            &mut item.request_chunks,
                            &off,
                        );
                    }
                    let lc = state
                        .get_or_load_internal_lifecycle(service, password)
                        .map_err(FrontendError::from)?;
                    Ok((lc, off))
                },
            )?;
            active_lifecycle = fresh_lifecycle;
            let equiv_locks: HashSet<LockPubKey> = all_equiv_proofs
                .iter()
                .map(|p| p.receipt_a.lock_pub)
                .collect();
            let keys = resolve_trusted_lock_keys(
                state,
                session,
                &security_policy,
                &active_lifecycle,
                &client,
                item.voucher.creator_profile.id.as_deref(),
                Some(&item.context.manifest),
                password,
            )
            .await?;
            base_trusted_keys = keys.0;
            independently_pinned_creator_keys = keys.1;
            if upgraded {
                if !item.request_chunks.is_empty() {
                    let mut dispatch2 =
                        crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                            &client,
                            &item.request_chunks,
                            CHECKOUT_BATCH_TIMEOUT,
                            &active_lifecycle.l2_probe_cache,
                        )
                        .await;
                    if let Some(wave0) = item.request_chunks.first() {
                        crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                            &client,
                            CHECKOUT_BATCH_TIMEOUT,
                            &active_lifecycle.l2_probe_cache,
                            wave0,
                            &mut dispatch2,
                            || {
                                build_checkout_hop0_catchup(
                                    state,
                                    session,
                                    &item.voucher,
                                    &opened_bundle,
                                    &item.anchor_id,
                                    &item.context.manifest,
                                    item.pow_base_bits,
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
                let mut retry_chunks: Vec<RequestChunk> = item
                    .request_chunks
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
                    let mut dispatch2 =
                        crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                            &client,
                            &retry_chunks,
                            CHECKOUT_BATCH_TIMEOUT,
                            &active_lifecycle.l2_probe_cache,
                        )
                        .await;
                    if let Some(wave0) = retry_chunks.first() {
                        crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                            &client,
                            CHECKOUT_BATCH_TIMEOUT,
                            &active_lifecycle.l2_probe_cache,
                            wave0,
                            &mut dispatch2,
                            || {
                                build_checkout_hop0_catchup(
                                    state,
                                    session,
                                    &item.voucher,
                                    &opened_bundle,
                                    &item.anchor_id,
                                    &item.context.manifest,
                                    item.pow_base_bits,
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

        results.push(VoucherDispatchResult {
            voucher: item.voucher,
            anchor_id: item.anchor_id,
            context: item.context,
            receipts: dispatch.receipts,
            had_retention_expired: dispatch.had_retention_expired,
            pending_retries: dispatch.pending_retries,
            base_trusted_keys,
            independently_pinned_creator_keys,
            trusted_guarantor_ids,
        });
    }

    if let Some(equiv_proof) = l2_gateway::detect_equivocation(&all_receipts_for_equiv) {
        all_equiv_proofs.push(equiv_proof);
    }
    let updated_offenders = if !all_equiv_proofs.is_empty() {
        state
            .with_session(session, |service| {
                let now_secs = sync_client::current_unix_timestamp().max(1);
                for equiv_proof in &all_equiv_proofs {
                    if let Err(e) = crate::l2_lifecycle::record_equivocation_and_refresh_cache(
                        state,
                        service,
                        &active_lifecycle.l2_probe_cache,
                        equiv_proof,
                        now_secs,
                        password,
                    ) {
                        log::warn!("Failed to record server equivocation proof: {}", e.message);
                    }
                }
                state.get_or_load_server_offender_list(service, password)
            })
            .ok()
            .flatten()
            .unwrap_or_default()
    } else {
        Default::default()
    };
    let offending_locks: HashSet<LockPubKey> = all_equiv_proofs
        .iter()
        .map(|p| p.receipt_a.lock_pub)
        .collect();

    let mut all_receipts = Vec::new();
    let mut base_trusted_set: HashSet<LockPubKey> = HashSet::new();
    let mut creator_pinned_set: HashSet<LockPubKey> = HashSet::new();
    let mut guarantor_set: HashSet<String> = HashSet::new();
    for res in &mut results {
        let admin_by_lock: HashMap<LockPubKey, [u8; 32]> = res
            .context
            .manifest
            .servers
            .iter()
            .map(|s| (s.lock_pub, s.admin_pub))
            .collect();
        if !all_equiv_proofs.is_empty() {
            let keep_key = |pk: &LockPubKey| {
                !offending_locks.contains(pk)
                    && !crate::l2_lifecycle::is_server_key_revoked(
                        &updated_offenders,
                        pk,
                        admin_by_lock.get(pk),
                    )
            };
            res.base_trusted_keys.retain(keep_key);
            res.independently_pinned_creator_keys.retain(keep_key);
        }
        merge_receipts_dedup(&mut all_receipts, res.receipts.clone());
        base_trusted_set.extend(res.base_trusted_keys.iter().copied());
        creator_pinned_set.extend(res.independently_pinned_creator_keys.iter().copied());
        guarantor_set.extend(res.trusted_guarantor_ids.iter().cloned());
    }

    Ok(CommitteeCheckoutDispatch {
        active_lifecycle,
        vouchers: results,
        all_receipts,
        base_trusted_keys: base_trusted_set.into_iter().collect(),
        independently_pinned_creator_keys: creator_pinned_set.into_iter().collect(),
        trusted_guarantor_ids: guarantor_set.into_iter().collect(),
        all_competing_entries,
        all_receipts_for_equiv,
    })
}

#[allow(clippy::too_many_arguments)]
fn commit_confirmed_checkout(
    state: &AppState,
    session: &crate::session::SessionToken,
    mut service: std::sync::MutexGuard<'_, human_money_core::app_service::AppService>,
    purchase_id: &str,
    bundle: &[u8],
    standards: &HashMap<String, String>,
    force_accept_tolerance_bundle: bool,
    outgoing_slot_states: &[(String, human_money_core::ObservedSlotState<'_>)],
    client: &reqwest::Client,
    commit_ctx: CommitteeCheckoutDispatch,
    quorum_certificates: &[human_money_core::humoco_proto::types::QuorumCertificate],
    reduced_guarantor_protection: bool,
    manifest_revision: Option<u64>,
    password: Option<&str>,
) -> Result<PurchaseCompletion, FrontendError> {
    let first_manifest = commit_ctx.vouchers.first().map(|v| &v.context.manifest);
    let signer_count = quorum_certificates
        .last()
        .map(|qc| qc.receipts.len())
        .or_else(|| first_manifest.map(|m| m.threshold as usize));
    let active_nodes_count = first_manifest.map(|m| m.servers.len());
    let l2_quorum = Some(crate::models::FrontendL2QuorumDto {
        status: "final".to_string(),
        signer_count,
        active_nodes_count,
        details: None,
    });

    let baseline_history = state
        .load_history_from_disk(&mut service, password)
        .map_err(FrontendError::from)?;
    let next_history_cell = std::cell::RefCell::new(None::<Vec<crate::models::TransactionRecord>>);
    let completion = service
        .complete_multi_checkout_purchase_with_companions(
            purchase_id,
            bundle,
            &commit_ctx.all_receipts,
            &commit_ctx.base_trusted_keys,
            &commit_ctx.independently_pinned_creator_keys,
            &commit_ctx.trusted_guarantor_ids,
            standards,
            now()?,
            force_accept_tolerance_bundle,
            outgoing_slot_states,
            password,
            |res, wallet| {
                let involved_vouchers_ids: Vec<String> = res
                    .involved_vouchers_details
                    .iter()
                    .map(|d| d.local_instance_id.clone())
                    .collect();
                let record = crate::models::TransactionRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    direction: "received".to_string(),
                    recipient_id: wallet.get_user_id().to_string(),
                    sender_id: res.header.sender_id.clone(),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                    summable_amounts: res.transfer_summary.summable_amounts.clone(),
                    countable_items: res.transfer_summary.countable_items.clone(),
                    involved_vouchers: if involved_vouchers_ids.is_empty() {
                        res.involved_vouchers.clone()
                    } else {
                        involved_vouchers_ids
                    },
                    involved_sources_details: Some(
                        res.involved_vouchers_details
                            .iter()
                            .cloned()
                            .map(Into::into)
                            .collect(),
                    ),
                    bundle_data: Vec::new(),
                    bundle_id: res.header.bundle_id.clone(),
                    notes: res
                        .header
                        .notes
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    sender_profile_name: res.header.sender_profile_name.clone(),
                    acknowledged_at: None,
                };
                let (blobs, next_hist) =
                    crate::state::prepare_receive_history_companion(&baseline_history, record)
                        .map_err(|e| {
                            human_money_core::Error::Storage(
                                human_money_core::StorageError::InvalidFormat(e.message),
                            )
                        })?;
                *next_history_cell.borrow_mut() = Some(next_hist);
                Ok(blobs)
            },
        )
        .map_err(FrontendError::from)?;

    if let Some(next_hist) = next_history_cell.into_inner() {
        state.write_cache_slot_for_service(&service, |c| &mut c.history, Some(next_hist));
    }
    if let Err(error) = state.refresh_events_cache(&mut service, password) {
        log::warn!("Checkout committed; event cache refresh failed: {}", error);
    }

    let mut verdict_fe: crate::models::FrontendCheckoutReleaseVerdict = completion.verdict.into();
    verdict_fe.reduced_guarantor_protection = reduced_guarantor_protection;
    verdict_fe.manifest_revision = manifest_revision;

    let is_replay = !completion.newly_committed;
    let (receive_payload, _) = build_receive_payload_and_record(
        state,
        &mut service,
        purchase_id,
        bundle,
        standards,
        completion.newly_committed,
        is_replay,
        verdict_fe.clone(),
        l2_quorum,
        false,
        password,
    )?;

    // Catch-up background completion for any committee servers that timed out during Green checkout
    let offenders = if commit_ctx
        .vouchers
        .iter()
        .any(|v| !v.pending_retries.is_empty())
    {
        Some(
            state
                .get_or_load_server_offender_list(&mut service, password)
                .unwrap_or_default(),
        )
    } else {
        None
    };
    for v_res in commit_ctx.vouchers {
        if v_res.pending_retries.is_empty() {
            continue;
        }
        let offenders_ref = offenders.as_ref().expect("loaded above");
        let retries: Vec<_> = v_res
            .pending_retries
            .into_iter()
            .filter(|(s, _)| {
                !crate::l2_lifecycle::is_server_key_revoked(
                    offenders_ref,
                    &s.lock_pub,
                    Some(&s.admin_pub),
                )
            })
            .collect();
        if retries.is_empty() {
            continue;
        }
        let retry_client = client.clone();
        let retry_probe_cache = commit_ctx.active_lifecycle.l2_probe_cache.clone();
        let catchup_queue = std::sync::Arc::clone(&state.pending_checkout_catchups);
        let wake = std::sync::Arc::clone(&state.intent_reconciliation_wake);
        let session_generation = session.generation;
        let bg_anchor_id = v_res.anchor_id;
        let bg_manifest = v_res.context.manifest;
        let bg_init_t_id = v_res.voucher.transactions.first().map(|t| t.t_id.clone());
        tokio::spawn(async move {
            let bg_res = crate::gateway_resolver::dispatch_lock_committee_batches(
                &retry_client,
                &retries,
                Duration::from_secs(4),
                &retry_probe_cache,
            )
            .await;
            if bg_res.receipts.is_empty() && bg_res.equivocation_proofs.is_empty() {
                return;
            }
            if let Ok(mut guard) = catchup_queue.lock() {
                if guard.len() < 64 {
                    guard.push(crate::state::PendingCheckoutCatchup {
                        session_generation,
                        anchor_id: bg_anchor_id,
                        manifest: bg_manifest,
                        init_t_id: bg_init_t_id,
                        probe_cache: retry_probe_cache,
                        dispatch: bg_res,
                    });
                }
            }
            wake.notify_one();
        });
    }

    drop(service);

    Ok(PurchaseCompletion {
        purchase_id: completion.purchase_id,
        newly_committed: completion.newly_committed,
        is_replay,
        verdict: verdict_fe,
        receive_payload: Some(receive_payload),
    })
}

/// Sync-Lock committee checkout orchestration.
///
/// - `N = 0` (`layer2_anchor == None`): Returns `OfflineOnly` verdict requiring manual trust approval.
/// - `N >= 1`: Prepares Leap-Lock `m..=k` `SyncLockBatchRequest` payloads across `1..=N` anchored
///   vouchers, fans them out in parallel across each committee, records `ConflictSeen` evidence,
///   and evaluates Green / Yellow / Red atomically.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn checkout_bundle(
    state: &AppState,
    session: &crate::session::SessionToken,
    purchase_id: &str,
    bundle: &[u8],
    standards: &HashMap<String, String>,
    force_accept_tolerance_bundle: bool,
    password: Option<&str>,
) -> Result<PurchaseCompletion, FrontendError> {
    // 1. Idempotent replay check before any network I/O
    if let Some(completion) =
        try_replay_completed_purchase(state, session, purchase_id, bundle, standards, password)?
    {
        return Ok(completion);
    }

    // 2 & 3. Decrypt bundle, handle N = 0 / replay / mixed-bundle gates, and prepare requests
    let prep = match prepare_checkout_bundle_requests(
        state,
        session,
        purchase_id,
        bundle,
        standards,
        password,
    )
    .await?
    {
        PreDispatchCheckoutOutcome::Early(completion) => return Ok(*completion),
        PreDispatchCheckoutOutcome::Prepared(boxed) => *boxed,
    };

    let merchant_id = prep.merchant_id.clone();
    let client = prep.client.clone();
    let opened_bundle = prep.opened_bundle.clone();

    // 4. Resolve trusted LockPubKeys, dispatch committee batches, handle 409/410 & equivocation
    let commit_ctx = dispatch_checkout_with_upgrade_and_equivocation(
        state,
        session,
        purchase_id,
        bundle,
        prep,
        password,
    )
    .await?;

    // 5. Evaluate outcome per voucher under Green-Rule & LÜCKE-03 isolation
    let mut combined_qcs = Vec::new();
    let mut final_outcome: Option<L2ProcessingOutcome> = None;
    let mut force_past_l2_retention = false;
    for v_res in &commit_ctx.vouchers {
        let eval_receipts: std::borrow::Cow<
            '_,
            [human_money_core::humoco_proto::types::LockReceipt],
        > = if v_res.receipts.iter().any(|r| {
            r.kind == human_money_core::humoco_proto::types::LockReceiptKind::ConflictSeen
                && r.slot != v_res.context.target_slot
        }) {
            let sidecars = state
                .with_session(session, |service| {
                    service
                        .with_wallet(|w| {
                            l2_gateway::merge_verified_voucher_l2_sidecars(
                                &v_res.voucher,
                                &v_res.anchor_id,
                                &v_res.context.manifest,
                                &opened_bundle,
                                Some(&w.profile),
                            )
                        })
                        .map_err(FrontendError::from)
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| {
                    l2_gateway::merge_verified_voucher_l2_sidecars(
                        &v_res.voucher,
                        &v_res.anchor_id,
                        &v_res.context.manifest,
                        &opened_bundle,
                        None,
                    )
                });
            let mut combined = v_res.receipts.clone();
            for qc in sidecars.quorum_certificates {
                if qc.slot != v_res.context.target_slot {
                    combined.extend(qc.receipts);
                }
            }
            std::borrow::Cow::Owned(combined)
        } else {
            std::borrow::Cow::Borrowed(&v_res.receipts)
        };

        let mut v_outcome = l2_gateway::evaluate_bundle_checkout(
            &v_res.voucher,
            &v_res.context.manifest,
            &v_res.context.target_slot,
            &v_res.context.target_child_lock,
            &v_res.context.target_entry_hash,
            &v_res.context.recipient_nonce,
            eval_receipts.as_ref(),
            l2_gateway::CheckoutTrustPolicy {
                merchant_id: &merchant_id,
                base_trusted_keys: &v_res.base_trusted_keys,
                independently_pinned_creator_keys: &v_res.independently_pinned_creator_keys,
                trusted_guarantor_ids: &v_res.trusted_guarantor_ids,
            },
        );
        if v_res.had_retention_expired
            && commit_ctx.all_competing_entries.is_empty()
            && l2_gateway::is_creator_redeem_for_recipient(&v_res.voucher, &merchant_id)
            && !v_res.voucher.is_past_courtesy_redeem_grace(None)
            && matches!(v_outcome, L2ProcessingOutcome::Yellow { .. })
        {
            v_outcome = L2ProcessingOutcome::Yellow {
                reason: "L2ServerRetentionExpiredNeedsManualApproval".to_string(),
            };
            force_past_l2_retention = true;
        }
        match v_outcome {
            L2ProcessingOutcome::Confirmed {
                quorum_certificates,
            } => {
                combined_qcs.extend(quorum_certificates);
            }
            L2ProcessingOutcome::Quarantined { .. } => {
                final_outcome = Some(v_outcome);
                break;
            }
            L2ProcessingOutcome::Yellow { .. } => {
                if final_outcome.is_none() {
                    final_outcome = Some(v_outcome);
                }
            }
            L2ProcessingOutcome::OfflineOnly => unreachable!("handled prior to anchored prepare"),
        }
    }
    let outcome = match final_outcome {
        Some(o @ L2ProcessingOutcome::Quarantined { .. }) => o,
        Some(_)
            if commit_ctx.vouchers.len() > 1
                && force_past_l2_retention
                && commit_ctx.vouchers.iter().any(|v| !v.had_retention_expired) =>
        {
            L2ProcessingOutcome::Yellow {
                reason: "MultiVoucherManualApproval".to_string(),
            }
        }
        Some(o) => o,
        None => L2ProcessingOutcome::Confirmed {
            quorum_certificates: combined_qcs,
        },
    };

    let owned_outgoing_states = if force_accept_tolerance_bundle
        && matches!(outcome, L2ProcessingOutcome::Confirmed { .. })
    {
        crate::services::l2_anchor_service::probe_incoming_bundle_outgoing_slots(
            state, session, bundle, password,
        )
        .await?
    } else {
        Vec::new()
    };
    let borrowed_outgoing_states: Vec<(String, human_money_core::ObservedSlotState<'_>)> =
        owned_outgoing_states
            .iter()
            .map(|(vid, obs)| (vid.clone(), obs.as_observed()))
            .collect();

    let reduced_guarantor_protection = commit_ctx.vouchers.iter().any(|v| {
        v.context
            .manifest
            .has_reduced_cosigner_protection()
            .unwrap_or(false)
    });
    let manifest_revision = commit_ctx
        .vouchers
        .first()
        .map(|v| v.context.manifest.revision);

    let mut service = state.lock_service()?;
    if !state.is_session_current(session, &service) {
        return Err(fail("Wallet changed during checkout"));
    }

    for competing_entry in &commit_ctx.all_competing_entries {
        if let Err(err) = service.record_checkout_upstream_conflict(
            bundle,
            competing_entry,
            DEFAULT_LOCK_POW_BASE_BITS,
            password,
        ) {
            log::warn!("Recording upstream conflict entry failed: {}", err);
        }
    }

    let mut recorded_anchors = HashSet::new();
    for v_res in &commit_ctx.vouchers {
        if recorded_anchors.insert(v_res.anchor_id) {
            crate::state::record_known_head_receipts(
                &mut service,
                &v_res.anchor_id,
                &commit_ctx.all_receipts_for_equiv,
                password,
            )?;
        }
    }

    match outcome {
        L2ProcessingOutcome::Confirmed {
            ref quorum_certificates,
        } => commit_confirmed_checkout(
            state,
            session,
            service,
            purchase_id,
            bundle,
            standards,
            force_accept_tolerance_bundle,
            &borrowed_outgoing_states,
            &client,
            commit_ctx,
            quorum_certificates,
            reduced_guarantor_protection,
            manifest_revision,
            password,
        ),
        L2ProcessingOutcome::Yellow { reason } => {
            let mut verdict_fe: crate::models::FrontendCheckoutReleaseVerdict =
                CheckoutReleaseVerdict::new(L2ProcessingOutcome::Yellow { reason }, false).into();
            verdict_fe.reduced_guarantor_protection = reduced_guarantor_protection;
            verdict_fe.manifest_revision = manifest_revision;
            Ok(build_uncommitted_receive_completion(
                state,
                &mut service,
                purchase_id,
                bundle,
                standards,
                false,
                force_past_l2_retention,
                verdict_fe,
                password,
            ))
        }
        L2ProcessingOutcome::Quarantined { reason } => {
            let mut verdict_fe: crate::models::FrontendCheckoutReleaseVerdict =
                CheckoutReleaseVerdict::new(L2ProcessingOutcome::Quarantined { reason }, false)
                    .into();
            verdict_fe.reduced_guarantor_protection = reduced_guarantor_protection;
            verdict_fe.manifest_revision = manifest_revision;
            Ok(build_uncommitted_receive_completion(
                state,
                &mut service,
                purchase_id,
                bundle,
                standards,
                false,
                false,
                verdict_fe,
                password,
            ))
        }
        L2ProcessingOutcome::OfflineOnly => unreachable!("handled prior to anchored prepare"),
    }
}

pub(crate) struct DispatchUpgradeResult {
    pub upgraded_manifest: Option<(AnchorManifest, u32)>,
    pub relocated: bool,
    pub relocated_lock_pubs: HashSet<LockPubKey>,
}

/// Records `410 revoked` notices and resolves any verified newer `AnchorManifest` from
/// `409 epoch_frozen` responses or manifest discovery (H7/H10 shared path for checkout, PoST & intents).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn resolve_manifest_upgrade_after_dispatch(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    anchor_id: &[u8; 32],
    creator_id: Option<&str>,
    guarantor_dids: &[String],
    lifecycle: &InternalLifecycleState,
    current_manifest: &AnchorManifest,
    dispatch: &crate::gateway_resolver::CommitteeDispatchResult,
    password: Option<&str>,
) -> Result<DispatchUpgradeResult, FrontendError> {
    let now_secs = sync_client::current_unix_timestamp();
    let mut relocated = false;
    let mut relocated_lock_pubs: HashSet<LockPubKey> = HashSet::new();
    if !dispatch.revoked_notices.is_empty() {
        let mut scratch_cache = lifecycle.l2_probe_cache.clone();
        let mut probe_cache_deltas = Vec::new();
        for (lock_pub, notice) in &dispatch.revoked_notices {
            if notice.replacement.is_some() {
                if let Some(expected_srv) = current_manifest
                    .servers
                    .iter()
                    .find(|s| s.lock_pub == *lock_pub)
                {
                    if let Some(probe) = crate::l2_lifecycle::try_follow_relocation_notice(
                        client,
                        &mut scratch_cache,
                        expected_srv,
                        notice,
                    )
                    .await
                    {
                        relocated_lock_pubs.insert(*lock_pub);
                        probe_cache_deltas.push(probe);
                    }
                }
            }
        }
        if !probe_cache_deltas.is_empty() {
            relocated = true;
            let _ = state.mutate_internal_lifecycle_for_session(session, password, |lc| {
                let mut changed = false;
                for probe in probe_cache_deltas {
                    changed |= crate::services::common::upsert_verified_lock_probe(
                        &mut lc.l2_probe_cache,
                        probe,
                    );
                }
                changed
            });
        }
        let _ = state.with_session(session, |service| {
            let _ = crate::l2_lifecycle::record_revoked_servers(
                service,
                anchor_id,
                &dispatch.revoked_notices,
                &current_manifest.servers,
                &relocated_lock_pubs,
                now_secs,
                password,
            );
            Ok(())
        });
    }

    let mut best_upgraded: Option<AnchorManifest> = None;
    for m in &dispatch.epoch_frozen_manifests {
        if m.revision > current_manifest.revision
            && m.verify_anchor_id(anchor_id).is_ok()
            && best_upgraded
                .as_ref()
                .map(|b| m.revision > b.revision)
                .unwrap_or(true)
        {
            best_upgraded = Some(m.clone());
        }
    }

    let all_unreachable = dispatch.receipts.is_empty()
        && dispatch.competing_entries.is_empty()
        && !dispatch.had_retention_expired
        && (!dispatch.transport_errors.is_empty() || !dispatch.rejected_errors.is_empty());
    if best_upgraded.is_none()
        && (all_unreachable
            || dispatch.had_epoch_frozen
            || !dispatch.epoch_frozen_manifests.is_empty())
    {
        if let Ok(Some(discovered)) = crate::l2_lifecycle::discover_anchor_manifest(
            state,
            session,
            client,
            anchor_id,
            creator_id,
            guarantor_dids,
            password,
        )
        .await
        {
            if discovered.revision > current_manifest.revision
                && discovered.verify_anchor_id(anchor_id).is_ok()
            {
                best_upgraded = Some(discovered);
            }
        }
    }

    Ok(DispatchUpgradeResult {
        upgraded_manifest: best_upgraded.map(|m| {
            let pow_bits = crate::services::common::max_pow_base_bits_for_servers(
                lifecycle,
                m.servers.iter().map(|s| s.lock_pub),
            );
            (m, pow_bits)
        }),
        relocated,
        relocated_lock_pubs,
    })
}
