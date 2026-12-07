use super::discovery::{
    apply_health_observations_and_collect_demotions, classify_server_probe_info, ServerProbeOutcome,
};
use super::rotation_policy::{
    apply_rotation_step_outcome, compute_proposal_phase, compute_quorum_creator_activity_secs,
    evaluate_imported_commit_transition, evaluate_polled_proposals_for_veto,
    evaluate_proposed_phase_transition, is_proposal_timelock_elapsed, record_cosigner_veto_sent,
    select_auto_growth_proposal, select_convergent_snapshot_subset, select_rotation_proposal,
    validate_in_place_delegation_refresh, verify_collected_import_acks, verify_single_import_ack,
    CommitPhaseDecision, ProposedPhaseDecision, RotationStepOutcome, VetoDecision,
};
use super::*;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use ed25519_dalek::SigningKey;
use human_money_core::humoco_proto::{
    crypto::{verify_ed25519_strict, DEFAULT_LOCK_POW_BASE_BITS},
    decode_hex_fixed,
    types::{LockPubKey, QuorumCertificate},
    AnchorManifest, CommitteeSignature, ImportAck, MigrationCert, MigrationProposal,
    SnapshotExport,
};
use human_money_core::services::{l2_gateway, l2_rotation};
use humoco_wot::ServerOffenderList;

use crate::models::FrontendError;
use crate::services::common::{
    normalize_sync_url, resolve_server_locator, upsert_verified_lock_probe,
};
use crate::settings::{InternalLifecycleState, SecurityPolicy};
use crate::state::AppState;
use crate::sync_client::{self, FrontendLockServerProbeResult, LockCommitSignOutcome};

#[allow(clippy::too_many_arguments)]
async fn dispatch_signed_veto_to_committee(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    manifest: &AnchorManifest,
    probe_cache: &BTreeMap<String, FrontendLockServerProbeResult>,
    veto: human_money_core::humoco_proto::MigrationVeto,
    reason: &str,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    let body = serde_json::json!({
        "action": "veto",
        "veto": veto,
    });
    let mut sent_any = false;
    for srv in &manifest.servers {
        let (write_url, _) = resolve_server_locator(srv, probe_cache);
        if sync_client::post_lock_freeze_action(client, &write_url, &body)
            .await
            .is_ok()
        {
            sent_any = true;
        }
    }
    if sent_any {
        state.with_session_required(
            session,
            "Wallet session changed after dispatching veto",
            |service| {
                let mut lc = load_lifecycle_state(service, password)?;
                record_cosigner_veto_sent(&mut lc, reason);
                save_lifecycle_state(service, &lc, password)
            },
        )?;
    }
    Ok(())
}

async fn is_server_healthy_and_non_revoked(
    client: &reqwest::Client,
    srv: &human_money_core::humoco_proto::ServerEntry,
    probe_cache: &BTreeMap<String, FrontendLockServerProbeResult>,
    offenders: &ServerOffenderList,
    now_secs: u64,
) -> bool {
    if crate::l2_lifecycle::is_server_key_revoked(offenders, &srv.lock_pub, Some(&srv.admin_pub)) {
        return false;
    }
    let (write_url, _) = resolve_server_locator(srv, probe_cache);
    let lock_hex = hex::encode(srv.lock_pub);
    let admin_hex = hex::encode(srv.admin_pub);
    matches!(
        sync_client::fetch_sync_info(client, &write_url).await,
        Ok(info)
            if classify_server_probe_info(&info, &lock_hex, &admin_hex, &write_url, now_secs)
                == ServerProbeOutcome::Healthy
    )
}

pub(super) async fn check_cosigner_vetoes(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    now_secs: u64,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    type CosignerVetoEntry = (String, AnchorManifest, u8, Vec<u8>);
    let (roles_and_manifests, probe_cache, offenders): (
        Vec<CosignerVetoEntry>,
        BTreeMap<String, FrontendLockServerProbeResult>,
        ServerOffenderList,
    ) = state.with_session_required(
        session,
        "Wallet session changed during cosigner veto scan",
        |service| {
            let lc = load_lifecycle_state(service, password)?;
            let probe_cache = state
                .get_or_load_internal_lifecycle(service, password)
                .map(|ilc| ilc.l2_probe_cache)
                .unwrap_or_default();
            let offenders = state.get_or_load_server_offender_list(service, password)?;
            let mut entries: Vec<(String, AnchorManifest, u8, Vec<u8>)> = Vec::new();
            let mut seen_pairs: BTreeSet<(String, u8)> = BTreeSet::new();

            // Build pubkey -> context_nonce map across active + non-expired archived veto keys
            let mut nonce_by_pub_hex: BTreeMap<String, Vec<u8>> = BTreeMap::new();
            if let (Some(ref pub_h), Some(ref nonce_h)) = (
                &lc.active_cosigner_veto_pub_hex,
                &lc.active_cosigner_veto_key_nonce,
            ) {
                if let Ok(nb) = hex::decode(nonce_h.trim()) {
                    nonce_by_pub_hex.insert(pub_h.clone(), nb);
                }
            }
            for archived in &lc.archived_cosigner_veto_key_nonces {
                if archived.expires_at_secs.is_some_and(|exp| now_secs > exp) {
                    continue;
                }
                if let Ok(nb) = hex::decode(archived.context_nonce_hex.trim()) {
                    nonce_by_pub_hex
                        .entry(archived.pub_hex.clone())
                        .or_insert(nb);
                }
            }

            service
                .with_wallet(|w| {
                    // 1. Explicit StoredCosignerRole entries
                    for r in lc.cosigner_roles.values() {
                        let Some(m) = w.profile.l2_anchor_manifests.get(&r.anchor_id) else {
                            continue;
                        };
                        let Ok(nonce) = hex::decode(&r.context_nonce_hex) else {
                            continue;
                        };
                        if seen_pairs.insert((r.anchor_id.clone(), r.cosigner_index)) {
                            entries.push((r.anchor_id.clone(), m.clone(), r.cosigner_index, nonce));
                        }
                    }
                    // 2. Scan all tracked manifests matching any active or archived veto pubkey
                    if !nonce_by_pub_hex.is_empty() {
                        for (aid_hex, m) in &w.profile.l2_anchor_manifests {
                            for (idx, pk) in m.authority.cosigner_mig_pubs.iter().enumerate() {
                                let pk_hex = hex::encode(pk);
                                if let Some(nb) = nonce_by_pub_hex.get(&pk_hex) {
                                    let c_idx = u8::try_from(idx).unwrap_or(0);
                                    if seen_pairs.insert((aid_hex.clone(), c_idx)) {
                                        entries.push((
                                            aid_hex.clone(),
                                            m.clone(),
                                            c_idx,
                                            nb.clone(),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                })
                .map_err(FrontendError::from)?;
            Ok((entries, probe_cache, offenders))
        },
    )?;

    for (anchor_hex, manifest, g_idx, ctx_nonce) in roles_and_manifests {
        let Ok(anchor_id) = decode_hex_fixed::<32>(&anchor_hex) else {
            continue;
        };

        let mut seen_hashes: HashSet<[u8; 32]> = HashSet::new();
        let mut polled_proposals: Vec<MigrationProposal> = Vec::new();
        for srv in &manifest.servers {
            let (write_url, _) = resolve_server_locator(srv, &probe_cache);
            if let Ok(Some(status)) =
                sync_client::get_lock_freeze_status(client, &write_url, &anchor_hex).await
            {
                if let Some(prop) = status.voted_proposal {
                    if prop.anchor_id == anchor_id && prop.from_rev == manifest.revision {
                        if let Ok(ph) = prop.core_digest() {
                            if seen_hashes.insert(ph) {
                                polled_proposals.push(prop);
                            }
                        }
                    }
                }
            }
        }

        let mut decisions = evaluate_polled_proposals_for_veto(&manifest, &polled_proposals, g_idx);
        let mut vetoed_hashes: HashSet<[u8; 32]> =
            decisions.iter().map(|d| d.proposal_hash).collect();

        for prop in &polled_proposals {
            let Ok(ph) = prop.core_digest() else {
                continue;
            };
            if vetoed_hashes.contains(&ph) {
                continue;
            }
            if matches!(
                prop.initiator,
                human_money_core::humoco_proto::ProposalInitiator::Cosigner { cosigner_index }
                    if cosigner_index == g_idx
            ) || prop
                .cosigner_cosigs
                .iter()
                .any(|c| c.cosigner_index == g_idx)
            {
                continue;
            }
            let removed_own_cosigner_servers: Vec<&human_money_core::humoco_proto::ServerEntry> =
                manifest
                    .servers
                    .iter()
                    .filter(|s| {
                        matches!(
                            s.nominated_by,
                            human_money_core::humoco_proto::NominatedBy::Cosigner(idx) if idx == g_idx
                        ) && !prop.new_servers.iter().any(|n| n.same_identity(s))
                    })
                    .collect();
            if !removed_own_cosigner_servers.is_empty() {
                let mut any_healthy = false;
                for rem in removed_own_cosigner_servers {
                    if is_server_healthy_and_non_revoked(
                        client,
                        rem,
                        &probe_cache,
                        &offenders,
                        now_secs,
                    )
                    .await
                    {
                        any_healthy = true;
                        break;
                    }
                }
                if any_healthy {
                    vetoed_hashes.insert(ph);
                    decisions.push(VetoDecision {
                        proposal_hash: ph,
                        reason: "unwarranted_standby_rotation_against_healthy_cosigner_server",
                    });
                }
            }
        }

        for VetoDecision {
            proposal_hash: prop_hash,
            reason,
        } in decisions
        {
            let veto_res = state.with_session_required(
                session,
                "Wallet session changed while signing cosigner veto",
                |service| {
                    service
                        .with_authorized_identity(
                            human_money_core::AccessMode::DailyPay,
                            password,
                            |_, id| {
                                let g_sk =
                                    l2_rotation::derive_cosigner_mig_signing_key(id, &ctx_nonce)?;
                                l2_rotation::sign_migration_veto(
                                    &g_sk,
                                    anchor_id,
                                    manifest.revision,
                                    prop_hash,
                                    now_secs.max(1),
                                )
                            },
                        )
                        .map_err(FrontendError::from)
                },
            )?;

            if let Ok(veto) = veto_res {
                dispatch_signed_veto_to_committee(
                    state,
                    session,
                    client,
                    &manifest,
                    &probe_cache,
                    veto,
                    reason,
                    password,
                )
                .await?;
            }
        }
    }

    Ok(())
}

/// Automatically vetoes unwarranted `HolderStandby` (when ANY removed server is healthy and
/// non-revoked) and `Cosigner` takeover proposals against creator-owned anchors.
pub(super) async fn check_creator_vetoes(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    now_secs: u64,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    type CreatorStandbyEntry = (String, AnchorManifest, Vec<u8>);
    let (creator_anchors, probe_cache, offenders): (
        Vec<CreatorStandbyEntry>,
        BTreeMap<String, FrontendLockServerProbeResult>,
        ServerOffenderList,
    ) = state.with_session_required(
        session,
        "Wallet session changed during creator standby veto scan",
        |service| {
            let probe_cache = state
                .get_or_load_internal_lifecycle(service, password)
                .map(|ilc| ilc.l2_probe_cache)
                .unwrap_or_default();
            let offenders = state.get_or_load_server_offender_list(service, password)?;
            let anchors = service
                .with_wallet(|w| {
                    w.profile
                        .l2_anchor_nonces
                        .iter()
                        .filter_map(|(aid_hex, nonce_hex)| {
                            let m = w.profile.l2_anchor_manifests.get(aid_hex)?;
                            let nb = hex::decode(nonce_hex.trim()).ok()?;
                            Some((aid_hex.clone(), m.clone(), nb))
                        })
                        .collect::<Vec<_>>()
                })
                .map_err(FrontendError::from)?;
            Ok((anchors, probe_cache, offenders))
        },
    )?;

    for (anchor_hex, manifest, creator_nonce) in creator_anchors {
        let Ok(anchor_id) = decode_hex_fixed::<32>(&anchor_hex) else {
            continue;
        };

        let mut seen_hashes: HashSet<[u8; 32]> = HashSet::new();
        let mut veto_candidates: Vec<(MigrationProposal, [u8; 32])> = Vec::new();
        for srv in &manifest.servers {
            let (write_url, _) = resolve_server_locator(srv, &probe_cache);
            if let Ok(Some(status)) =
                sync_client::get_lock_freeze_status(client, &write_url, &anchor_hex).await
            {
                if let Some(prop) = status.voted_proposal {
                    if prop.anchor_id == anchor_id
                        && prop.from_rev == manifest.revision
                        && matches!(
                            prop.initiator,
                            human_money_core::humoco_proto::ProposalInitiator::HolderStandby
                                | human_money_core::humoco_proto::ProposalInitiator::Cosigner { .. }
                        )
                    {
                        if let Ok(ph) = prop.core_digest() {
                            if seen_hashes.insert(ph) {
                                veto_candidates.push((prop, ph));
                            }
                        }
                    }
                }
            }
        }

        for (prop, prop_hash) in veto_candidates {
            let veto_reason: Option<&'static str> = match prop.initiator {
                human_money_core::humoco_proto::ProposalInitiator::Creator => None,
                human_money_core::humoco_proto::ProposalInitiator::Cosigner { .. } => {
                    Some("unwarranted_cosigner_takeover_while_creator_active")
                }
                human_money_core::humoco_proto::ProposalInitiator::HolderStandby => {
                    let removed_servers: Vec<&human_money_core::humoco_proto::ServerEntry> =
                        manifest
                            .servers
                            .iter()
                            .filter(|s| !prop.new_servers.iter().any(|n| n.same_identity(s)))
                            .collect();
                    if removed_servers.is_empty() {
                        None
                    } else {
                        let mut any_removed_healthy = false;
                        for rem in removed_servers {
                            if is_server_healthy_and_non_revoked(
                                client,
                                rem,
                                &probe_cache,
                                &offenders,
                                now_secs,
                            )
                            .await
                            {
                                any_removed_healthy = true;
                                break;
                            }
                        }
                        if any_removed_healthy {
                            Some("unwarranted_holder_standby_against_healthy_server")
                        } else {
                            None
                        }
                    }
                }
            };
            let Some(reason) = veto_reason else {
                continue;
            };

            let veto_res = state.with_session_required(
                session,
                "Wallet session changed while signing creator standby veto",
                |service| {
                    service
                        .with_authorized_identity(
                            human_money_core::AccessMode::DailyPay,
                            password,
                            |_, id| {
                                let c_sk =
                                    l2_gateway::derive_anchor_mig_signing_key(id, &creator_nonce)?;
                                l2_rotation::sign_migration_veto(
                                    &c_sk,
                                    anchor_id,
                                    manifest.revision,
                                    prop_hash,
                                    now_secs.max(1),
                                )
                            },
                        )
                        .map_err(FrontendError::from)
                },
            )?;

            if let Ok(veto) = veto_res {
                dispatch_signed_veto_to_committee(
                    state,
                    session,
                    client,
                    &manifest,
                    &probe_cache,
                    veto,
                    reason,
                    password,
                )
                .await?;
            }
        }
    }

    Ok(())
}

struct ImportedStateBundle {
    imported_state_hash: [u8; 32],
    import_acks: Vec<ImportAck>,
    import_snapshots: Vec<SnapshotExport>,
    import_quorum_certificates: Vec<QuorumCertificate>,
}

#[derive(Clone, Copy)]
struct RotationEnv<'a> {
    state: &'a AppState,
    session: &'a crate::session::SessionToken,
    security_policy: &'a SecurityPolicy,
    lifecycle: &'a InternalLifecycleState,
    client: &'a reqwest::Client,
    now_secs: u64,
    password: Option<&'a str>,
}

fn phase_proposal_revs(phase: &StoredRotationPhase) -> (u64, u64) {
    match phase {
        StoredRotationPhase::Proposed { proposal, .. }
        | StoredRotationPhase::Imported { proposal, .. } => (proposal.from_rev, proposal.to_rev),
    }
}

enum ProposedStepResult {
    EarlyOutcome(RotationStepOutcome),
    ReadyToCommit(Box<MigrationProposal>, ImportedStateBundle),
}

async fn resolve_rotation_precheck_outcome(
    env: RotationEnv<'_>,
    anchor_id: [u8; 32],
    proposal_from_rev: u64,
    proposal_to_rev: u64,
) -> Result<Option<RotationStepOutcome>, FrontendError> {
    let RotationEnv {
        state,
        session,
        client,
        password,
        ..
    } = env;
    let (creator_did, guarantor_dids): (Option<String>, Vec<String>) = state
        .with_session_required(
            session,
            "Wallet session changed before checking anchor metadata",
            |service| {
                service
                    .with_wallet(|w| {
                        let mut c_did = None;
                        let mut g_set = BTreeSet::new();
                        for inst in w.voucher_store.vouchers.values() {
                            if inst.voucher.layer2_anchor == Some(anchor_id) {
                                if c_did.is_none() {
                                    c_did = inst.voucher.creator_profile.id.clone();
                                }
                                for sig in &inst.voucher.signatures {
                                    if sig.role.eq_ignore_ascii_case("guarantor")
                                        && !sig.signer_id.trim().is_empty()
                                    {
                                        g_set.insert(sig.signer_id.clone());
                                    }
                                }
                            }
                        }
                        (c_did, g_set.into_iter().collect())
                    })
                    .map_err(FrontendError::from)
            },
        )?;

    if let Ok(Some(discovered)) = discover_anchor_manifest(
        state,
        session,
        client,
        &anchor_id,
        creator_did.as_deref(),
        &guarantor_dids,
        password,
    )
    .await
    {
        if discovered.revision >= proposal_to_rev {
            return Ok(Some(RotationStepOutcome::Completed {
                new_revision: discovered.revision,
            }));
        }
        if discovered.revision != proposal_from_rev {
            return Ok(Some(RotationStepOutcome::Aborted {
                reason: format!(
                    "Discovered manifest revision {} superseded proposal from_rev {}",
                    discovered.revision, proposal_from_rev
                ),
            }));
        }
    }

    Ok(None)
}

async fn drive_proposed_rotation_phase(
    env: RotationEnv<'_>,
    anchor_id: [u8; 32],
    anchor_hex: &str,
    manifest: &AnchorManifest,
    proposal: MigrationProposal,
    effective_at_secs: u64,
) -> Result<ProposedStepResult, FrontendError> {
    let RotationEnv {
        state,
        session,
        lifecycle,
        client,
        now_secs,
        password,
        ..
    } = env;

    if !is_proposal_timelock_elapsed(effective_at_secs, now_secs) {
        return Ok(ProposedStepResult::EarlyOutcome(
            RotationStepOutcome::InProgress(Box::new(StoredRotationPhase::Proposed {
                proposal,
                effective_at_secs,
            })),
        ));
    }

    let prop_hash = proposal
        .core_digest()
        .map_err(|e| lifecycle_err(format!("Invalid migration proposal: {}", e)))?;
    let abort_threshold = manifest
        .servers
        .len()
        .saturating_sub(usize::from(manifest.threshold))
        .saturating_add(1);

    // Ensure permanent freeze & collect >= Q_old FreezeSnapshots
    let mut candidate_exports: Vec<SnapshotExport> = Vec::new();
    let mut aborted_votes: HashSet<LockPubKey> = HashSet::new();
    for srv in &manifest.servers {
        let (write_url, _) = resolve_server_locator(srv, &lifecycle.l2_probe_cache);
        let mut got_export = false;
        if let Ok(Some(st)) =
            sync_client::get_lock_freeze_status(client, &write_url, anchor_hex).await
        {
            if let Some(m) = st.active_manifest {
                if m.revision > manifest.revision && m.verify_anchor_id(&anchor_id).is_ok() {
                    let new_rev = m.revision;
                    state.with_session_required(
                        session,
                        "Wallet session changed before committing discovered active manifest",
                        |service| {
                            service
                                .update_l2_anchor_manifest(m.clone(), password)
                                .map_err(FrontendError::from)?;
                            let mut lc = load_lifecycle_state(service, password)?;
                            let entry = lc
                                .anchors
                                .entry(anchor_hex.to_string())
                                .or_insert_with(|| StoredAnchorHealth::new(anchor_hex.to_string()));
                            apply_rotation_step_outcome(
                                entry,
                                Ok(&RotationStepOutcome::Completed {
                                    new_revision: new_rev,
                                }),
                            );
                            save_lifecycle_state(service, &lc, password)?;
                            state
                                .mutate_internal_lifecycle(service, password, |ilc| {
                                    ilc.l2_anchor_last_checked_secs
                                        .insert(anchor_hex.to_string(), now_secs);
                                })
                                .map_err(FrontendError::from)
                                .map(|_| ())
                        },
                    )?;
                    return Ok(ProposedStepResult::EarlyOutcome(
                        RotationStepOutcome::Completed {
                            new_revision: new_rev,
                        },
                    ));
                }
            }

            let mut export_matches = false;
            if let Some(exp) = st.snapshot_export {
                if exp.snapshot.lock_pub == srv.lock_pub {
                    export_matches =
                        exp.snapshot.permanent && exp.snapshot.proposal_hash == Some(prop_hash);
                    candidate_exports.push(exp);
                    got_export = true;
                }
            }

            let voted_matches = st
                .voted_proposal
                .as_ref()
                .and_then(|p| p.core_digest().ok())
                .is_some_and(|h| h == prop_hash);
            let voted_different = st
                .voted_proposal
                .as_ref()
                .and_then(|p| p.core_digest().ok())
                .is_some_and(|h| h != prop_hash);
            let reported_active_without_proposal = st
                .bucket_freeze_state
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("active"))
                && !voted_matches
                && !export_matches;
            if voted_different || reported_active_without_proposal {
                aborted_votes.insert(srv.lock_pub);
            }
        }
        if !got_export && !aborted_votes.contains(&srv.lock_pub) {
            let fetch_body = serde_json::json!({
                "action": "fetch_snapshot",
                "anchor_id": anchor_hex,
            });
            if let Ok(val) =
                sync_client::post_lock_freeze_action(client, &write_url, &fetch_body).await
            {
                if let Some(exp_val) = val.get("snapshot_export").cloned() {
                    if let Ok(exp) = serde_json::from_value::<SnapshotExport>(exp_val) {
                        if exp.snapshot.lock_pub == srv.lock_pub {
                            candidate_exports.push(exp);
                        }
                    }
                }
            }
        }
    }

    if aborted_votes.len() >= abort_threshold {
        return Ok(ProposedStepResult::EarlyOutcome(
            RotationStepOutcome::Aborted {
                reason: "Rotation proposal was vetoed or cleared on committee".to_string(),
            },
        ));
    }

    let qcs: Vec<QuorumCertificate> = state.with_session_required(
        session,
        "Wallet session changed while driving L2 rotation",
        |service| {
            service
                .with_wallet(|w| {
                    w.profile
                        .l2_quorum_certificates
                        .iter()
                        .filter(|(t_id, _)| {
                            w.voucher_store.vouchers.values().any(|inst| {
                                inst.voucher.layer2_anchor == Some(anchor_id)
                                    && inst.voucher.transactions.iter().any(|t| &t.t_id == *t_id)
                            })
                        })
                        .flat_map(|(_, qcs)| qcs.iter().cloned())
                        .collect::<Vec<_>>()
                })
                .map_err(FrontendError::from)
        },
    )?;

    let (proposal, exports, expected_state_hash) = match evaluate_proposed_phase_transition(
        anchor_id,
        manifest,
        proposal,
        effective_at_secs,
        candidate_exports,
        &qcs,
        DEFAULT_LOCK_POW_BASE_BITS,
        now_secs,
    )? {
        ProposedPhaseDecision::WaitTimelock(p) | ProposedPhaseDecision::AwaitSnapshots(p) => {
            return Ok(ProposedStepResult::EarlyOutcome(
                RotationStepOutcome::InProgress(Box::new(p)),
            ))
        }
        ProposedPhaseDecision::ReadyToImport {
            proposal,
            verified_exports,
            expected_state_hash,
        } => (proposal, verified_exports, expected_state_hash),
    };

    let mut import_acks: Vec<ImportAck> = Vec::with_capacity(proposal.new_servers.len());
    for new_srv in &proposal.new_servers {
        let (write_url, _) = resolve_server_locator(new_srv, &lifecycle.l2_probe_cache);
        let ack = sync_client::post_lock_import(
            client, &write_url, &anchor_id, manifest, &proposal, &exports, &qcs,
        )
        .await
        .map_err(|e| lifecycle_err(e.to_string()))?;
        verify_single_import_ack(
            &ack,
            &new_srv.lock_pub,
            &anchor_id,
            &proposal,
            &expected_state_hash,
        )?;
        import_acks.push(ack);
    }
    verify_collected_import_acks(&import_acks, &anchor_id, &proposal, &expected_state_hash)?;

    Ok(ProposedStepResult::ReadyToCommit(
        Box::new(proposal),
        ImportedStateBundle {
            imported_state_hash: expected_state_hash,
            import_acks,
            import_snapshots: exports,
            import_quorum_certificates: qcs,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
async fn run_stateless_imports_for_hash(
    client: &reqwest::Client,
    lifecycle: &InternalLifecycleState,
    anchor_id: &[u8; 32],
    manifest: &AnchorManifest,
    proposal: &MigrationProposal,
    exports: &[SnapshotExport],
    qcs: &[QuorumCertificate],
    target_hash: &[u8; 32],
) -> Result<Vec<ImportAck>, FrontendError> {
    let mut import_acks: Vec<ImportAck> = Vec::with_capacity(proposal.new_servers.len());
    for new_srv in &proposal.new_servers {
        let (write_url, _) = resolve_server_locator(new_srv, &lifecycle.l2_probe_cache);
        let ack = sync_client::post_lock_import(
            client, &write_url, anchor_id, manifest, proposal, exports, qcs,
        )
        .await
        .map_err(|e| lifecycle_err(e.to_string()))?;
        verify_single_import_ack(&ack, &new_srv.lock_pub, anchor_id, proposal, target_hash)?;
        import_acks.push(ack);
    }
    verify_collected_import_acks(&import_acks, anchor_id, proposal, target_hash)?;
    Ok(import_acks)
}

async fn collect_commit_sigs_or_conflicts(
    client: &reqwest::Client,
    lifecycle: &InternalLifecycleState,
    manifest: &AnchorManifest,
    anchor_id: &[u8; 32],
    proposal: &MigrationProposal,
    imported_state_hash: &[u8; 32],
    import_acks: &[ImportAck],
) -> (Vec<CommitteeSignature>, BTreeMap<[u8; 32], usize>) {
    let Ok(prop_hash) = proposal.core_digest() else {
        return (Vec::new(), BTreeMap::new());
    };
    let commit_digest =
        MigrationCert::commit_digest(anchor_id, &prop_hash, proposal.to_rev, imported_state_hash);
    let mut commit_sigs: Vec<CommitteeSignature> = Vec::new();
    let mut conflict_hashes: BTreeMap<[u8; 32], usize> = BTreeMap::new();
    for old_srv in &manifest.servers {
        let (write_url, _) = resolve_server_locator(old_srv, &lifecycle.l2_probe_cache);
        match sync_client::post_lock_commit_sign(
            client,
            &write_url,
            anchor_id,
            proposal,
            imported_state_hash,
            import_acks,
        )
        .await
        {
            Ok(LockCommitSignOutcome::Signed(cs)) => {
                if cs.lock_pub == old_srv.lock_pub
                    && cs.committed_at > 0
                    && verify_ed25519_strict(&cs.lock_pub, &commit_digest, &cs.sig)
                    && !commit_sigs
                        .iter()
                        .any(|existing| existing.lock_pub == cs.lock_pub)
                {
                    commit_sigs.push(cs);
                }
            }
            Ok(LockCommitSignOutcome::StateHashConflict {
                committed_state_hash,
            }) => {
                *conflict_hashes.entry(committed_state_hash).or_insert(0) += 1;
            }
            Err(_) => {}
        }
        if commit_sigs.len() >= usize::from(manifest.threshold) {
            break;
        }
    }
    (commit_sigs, conflict_hashes)
}

async fn fetch_fresh_committee_exports(
    client: &reqwest::Client,
    lifecycle: &InternalLifecycleState,
    manifest: &AnchorManifest,
    anchor_hex: &str,
) -> Vec<SnapshotExport> {
    let mut fetched: Vec<SnapshotExport> = Vec::new();
    for srv in &manifest.servers {
        let (write_url, _) = resolve_server_locator(srv, &lifecycle.l2_probe_cache);
        if let Ok(Some(st)) =
            sync_client::get_lock_freeze_status(client, &write_url, anchor_hex).await
        {
            if let Some(exp) = st.snapshot_export {
                if exp.snapshot.lock_pub == srv.lock_pub {
                    fetched.push(exp);
                    continue;
                }
            }
        }
        let fetch_body = serde_json::json!({
            "action": "fetch_snapshot",
            "anchor_id": anchor_hex,
        });
        if let Ok(val) = sync_client::post_lock_freeze_action(client, &write_url, &fetch_body).await
        {
            if let Some(exp_val) = val.get("snapshot_export").cloned() {
                if let Ok(exp) = serde_json::from_value::<SnapshotExport>(exp_val) {
                    if exp.snapshot.lock_pub == srv.lock_pub {
                        fetched.push(exp);
                    }
                }
            }
        }
    }
    fetched
}

async fn drive_imported_rotation_phase(
    env: RotationEnv<'_>,
    anchor_id: [u8; 32],
    anchor_hex: &str,
    manifest: AnchorManifest,
    proposal: MigrationProposal,
    mut imported: ImportedStateBundle,
) -> Result<RotationStepOutcome, FrontendError> {
    let RotationEnv {
        state,
        session,
        security_policy,
        lifecycle,
        client,
        now_secs,
        password,
    } = env;

    let (mut commit_sigs, conflict_hashes) = collect_commit_sigs_or_conflicts(
        client,
        lifecycle,
        &manifest,
        &anchor_id,
        &proposal,
        &imported.imported_state_hash,
        &imported.import_acks,
    )
    .await;

    // T-K4-4: Converge onto an already-committed state hash if threshold not yet met.
    if commit_sigs.len() < usize::from(manifest.threshold) && !conflict_hashes.is_empty() {
        let mut candidates: Vec<([u8; 32], usize)> = conflict_hashes.into_iter().collect();
        candidates.sort_by(|(h1, c1), (h2, c2)| c2.cmp(c1).then_with(|| h1.cmp(h2)));
        let mut combined =
            fetch_fresh_committee_exports(client, lifecycle, &manifest, anchor_hex).await;
        combined.extend(imported.import_snapshots.iter().cloned());
        for (target_hash, _) in candidates {
            let Some((conv_snaps, conv_qcs)) = select_convergent_snapshot_subset(
                &anchor_id,
                &manifest,
                &proposal,
                &combined,
                &imported.import_quorum_certificates,
                DEFAULT_LOCK_POW_BASE_BITS,
                target_hash,
            ) else {
                continue;
            };
            if let Ok(conv_acks) = run_stateless_imports_for_hash(
                client,
                lifecycle,
                &anchor_id,
                &manifest,
                &proposal,
                &conv_snaps,
                &conv_qcs,
                &target_hash,
            )
            .await
            {
                let (conv_sigs, _) = collect_commit_sigs_or_conflicts(
                    client,
                    lifecycle,
                    &manifest,
                    &anchor_id,
                    &proposal,
                    &target_hash,
                    &conv_acks,
                )
                .await;
                if conv_sigs.len() >= usize::from(manifest.threshold)
                    || conv_sigs.len() > commit_sigs.len()
                {
                    imported.imported_state_hash = target_hash;
                    imported.import_acks = conv_acks;
                    imported.import_snapshots = conv_snaps;
                    imported.import_quorum_certificates = conv_qcs;
                    commit_sigs = conv_sigs;
                }
                if commit_sigs.len() >= usize::from(manifest.threshold) {
                    break;
                }
            }
        }
    }

    let next_manifest = match evaluate_imported_commit_transition(
        &manifest,
        &anchor_id,
        proposal,
        imported.imported_state_hash,
        imported.import_acks,
        imported.import_snapshots.clone(),
        imported.import_quorum_certificates.clone(),
        commit_sigs,
    )? {
        CommitPhaseDecision::AwaitCommitSigs(phase) => {
            return Ok(RotationStepOutcome::InProgress(Box::new(phase)))
        }
        CommitPhaseDecision::Finalized(m) => m,
    };

    // Finalize new committee targets first with full import snapshots/QCs, then retire old servers.
    let mut finalized_urls = HashSet::new();
    for srv in &next_manifest.servers {
        let (write_url, _) = resolve_server_locator(srv, &lifecycle.l2_probe_cache);
        if finalized_urls.insert(write_url.clone()) {
            let _ = sync_client::post_lock_commit_finalize(
                client,
                &write_url,
                &anchor_id,
                &next_manifest,
                &imported.import_snapshots,
                &imported.import_quorum_certificates,
            )
            .await;
        }
    }
    for srv in &manifest.servers {
        let (write_url, _) = resolve_server_locator(srv, &lifecycle.l2_probe_cache);
        if finalized_urls.insert(write_url.clone()) {
            let _ = sync_client::post_lock_commit_finalize(
                client,
                &write_url,
                &anchor_id,
                &next_manifest,
                &[],
                &[],
            )
            .await;
        }
    }

    let new_rev = next_manifest.revision;
    state.with_session_required(
        session,
        "Wallet session changed before committing rotated anchor manifest",
        |service| {
            service
                .update_l2_anchor_manifest(next_manifest.clone(), password)
                .map_err(FrontendError::from)?;
            let mut lc = load_lifecycle_state(service, password)?;
            let entry = lc
                .anchors
                .entry(anchor_hex.to_string())
                .or_insert_with(|| StoredAnchorHealth::new(anchor_hex.to_string()));
            apply_rotation_step_outcome(
                entry,
                Ok(&RotationStepOutcome::Completed {
                    new_revision: new_rev,
                }),
            );
            save_lifecycle_state(service, &lc, password)?;
            state
                .mutate_internal_lifecycle(service, password, |ilc| {
                    ilc.l2_anchor_last_checked_secs
                        .insert(anchor_hex.to_string(), now_secs);
                })
                .map_err(FrontendError::from)
                .map(|_| ())
        },
    )?;

    mirror_manifest_to_own_syncs(client, security_policy, &anchor_id, &next_manifest).await;
    Ok(RotationStepOutcome::Completed {
        new_revision: new_rev,
    })
}

async fn drive_active_rotation(
    env: RotationEnv<'_>,
    anchor_id: [u8; 32],
    manifest: AnchorManifest,
    phase: StoredRotationPhase,
) -> Result<RotationStepOutcome, FrontendError> {
    let anchor_hex = hex::encode(anchor_id);
    let (proposal_from_rev, proposal_to_rev) = phase_proposal_revs(&phase);

    if manifest.revision >= proposal_to_rev {
        return Ok(RotationStepOutcome::Completed {
            new_revision: manifest.revision,
        });
    }
    if manifest.revision != proposal_from_rev {
        return Ok(RotationStepOutcome::Aborted {
            reason: format!(
                "Stored rotation proposal from_rev {} mismatches active manifest revision {}",
                proposal_from_rev, manifest.revision
            ),
        });
    }

    if let Some(outcome) =
        resolve_rotation_precheck_outcome(env, anchor_id, proposal_from_rev, proposal_to_rev)
            .await?
    {
        return Ok(outcome);
    }

    let (proposal, imported_bundle) = match phase {
        StoredRotationPhase::Proposed {
            proposal,
            effective_at_secs,
        } => {
            match drive_proposed_rotation_phase(
                env,
                anchor_id,
                &anchor_hex,
                &manifest,
                proposal,
                effective_at_secs,
            )
            .await?
            {
                ProposedStepResult::EarlyOutcome(outcome) => return Ok(outcome),
                ProposedStepResult::ReadyToCommit(proposal, imported) => (*proposal, imported),
            }
        }
        StoredRotationPhase::Imported {
            proposal,
            imported_state_hash_hex,
            import_acks,
            import_snapshots,
            import_quorum_certificates,
        } => {
            let imported_state_hash =
                decode_hex_fixed::<32>(&imported_state_hash_hex).map_err(lifecycle_err)?;
            verify_collected_import_acks(
                &import_acks,
                &anchor_id,
                &proposal,
                &imported_state_hash,
            )?;
            (
                proposal,
                ImportedStateBundle {
                    imported_state_hash,
                    import_acks,
                    import_snapshots,
                    import_quorum_certificates,
                },
            )
        }
    };

    drive_imported_rotation_phase(
        env,
        anchor_id,
        &anchor_hex,
        manifest,
        proposal,
        imported_bundle,
    )
    .await
}

async fn initiate_rotation_proposal(
    env: RotationEnv<'_>,
    anchor_id: [u8; 32],
    anchor_hex: &str,
    manifest: &AnchorManifest,
    proposal: MigrationProposal,
) -> Result<(), FrontendError> {
    let RotationEnv {
        state,
        session,
        lifecycle,
        client,
        now_secs,
        password,
        ..
    } = env;

    let prop_body = serde_json::json!({
        "action": "propose",
        "proposal": proposal,
        "current_manifest": manifest,
    });
    let mut accepted_effective_ats: Vec<Option<u64>> = Vec::new();
    for srv in &manifest.servers {
        let (write_url, _) = resolve_server_locator(srv, &lifecycle.l2_probe_cache);
        if let Ok(resp) = sync_client::post_lock_freeze_action(client, &write_url, &prop_body).await
        {
            accepted_effective_ats.push(resp.get("effective_at").and_then(|v| v.as_u64()));
        }
    }

    if let Some(phase) = compute_proposal_phase(
        manifest,
        proposal,
        &accepted_effective_ats,
        manifest.threshold,
        now_secs,
    ) {
        let phase_effective_at = match &phase {
            StoredRotationPhase::Proposed {
                effective_at_secs, ..
            } => *effective_at_secs,
            StoredRotationPhase::Imported { .. } => now_secs,
        };
        state.with_session_required(
            session,
            "Wallet session changed after proposing L2 rotation",
            |service| {
                let mut lc = load_lifecycle_state(service, password)?;
                let health = lc
                    .anchors
                    .entry(anchor_hex.to_string())
                    .or_insert_with(|| StoredAnchorHealth::new(anchor_hex.to_string()));
                health.active_rotation = Some(phase.clone());
                health.last_error = None;
                save_lifecycle_state(service, &lc, password)
            },
        )?;

        if is_proposal_timelock_elapsed(phase_effective_at, now_secs) {
            let step_result = drive_active_rotation(env, anchor_id, manifest.clone(), phase).await;
            state.with_session_required(
                session,
                "Wallet session changed after driving L2 rotation step",
                |service| {
                    let mut lc = load_lifecycle_state(service, password)?;
                    let health = lc
                        .anchors
                        .entry(anchor_hex.to_string())
                        .or_insert_with(|| StoredAnchorHealth::new(anchor_hex.to_string()));
                    match &step_result {
                        Ok(outcome) => {
                            apply_rotation_step_outcome(health, Ok(outcome));
                        }
                        Err(err) => {
                            apply_rotation_step_outcome(health, Err(err.message.as_str()));
                        }
                    }
                    save_lifecycle_state(service, &lc, password)?;
                    if step_result.is_ok() {
                        state
                            .mutate_internal_lifecycle(service, password, |ilc| {
                                ilc.l2_anchor_last_checked_secs
                                    .insert(anchor_hex.to_string(), now_secs);
                            })
                            .map_err(FrontendError::from)?;
                    }
                    Ok(())
                },
            )?;
        }
    }

    Ok(())
}

struct TickScanContext {
    anchors_to_check: Vec<(String, AnchorManifest, Option<StoredCosignerRole>, bool)>,
    offenders: ServerOffenderList,
    known_source_prio_by_url: BTreeMap<String, u8>,
    own_write_url_norm: Option<String>,
    outflow_allowed: bool,
}

enum TickCollectOutcome {
    Early,
    Ready(TickScanContext),
}

struct AnchorHealthProbeReport {
    unhealthy_now: HashSet<String>,
    revoked_now: HashSet<String>,
    last_creator_activity_secs: u64,
}

fn collect_lifecycle_tick_anchors(
    state: &AppState,
    session: &crate::session::SessionToken,
    security_policy: &SecurityPolicy,
    now_secs: u64,
    force: bool,
    password: Option<&str>,
) -> Result<Option<TickScanContext>, FrontendError> {
    match state.with_session_required(
        session,
        "Wallet session changed during L2 lifecycle tick",
        |service| {
            let mut internal_lc = state
                .get_or_load_internal_lifecycle(service, password)
                .map_err(FrontendError::from)?;
            if !force
                && now_secs.saturating_sub(internal_lc.l2_last_tick_secs)
                    < HEALTH_CHECK_INTERVAL_SECS
            {
                return Ok(TickCollectOutcome::Early);
            }
            internal_lc.l2_last_tick_secs = now_secs;
            state
                .save_internal_lifecycle(service, internal_lc, password)
                .map_err(FrontendError::from)?;
            let lc = load_lifecycle_state(service, password)?;
            let anchors: Vec<(String, AnchorManifest, Option<StoredCosignerRole>, bool)> = service
                .with_wallet(|w| {
                    w.profile
                        .l2_anchor_manifests
                        .iter()
                        .map(|(aid, m)| {
                            let has_creator = w.profile.l2_anchor_nonces.contains_key(aid);
                            let g_role = lc.cosigner_roles.get(aid).cloned();
                            (aid.clone(), m.clone(), g_role, has_creator)
                        })
                        .collect()
                })
                .map_err(FrontendError::from)?;
            let offenders = state.get_or_load_server_offender_list(service, password)?;
            let known_sources = crate::services::l2_anchor_service::collect_known_sync_sources(
                state,
                service,
                security_policy,
                password,
            );
            let mut known_source_prio_by_url: BTreeMap<String, u8> = BTreeMap::new();
            for s in known_sources {
                let norm = normalize_sync_url(&s.write_url);
                if !norm.is_empty() {
                    known_source_prio_by_url
                        .entry(norm)
                        .and_modify(|p| *p = (*p).min(s.priority))
                        .or_insert(s.priority);
                }
            }
            if let Ok(contacts) = state.load_contacts(service, password) {
                for c in contacts {
                    for d in c.syncs {
                        let norm = normalize_sync_url(&d.write_url);
                        if !norm.is_empty() {
                            known_source_prio_by_url.entry(norm).or_insert(2);
                        }
                    }
                }
            }
            let own_write_url_norm = state
                .get_or_load_own_sync_descriptor(service, password)
                .ok()
                .flatten()
                .map(|d| normalize_sync_url(&d.write_url))
                .filter(|u| !u.is_empty());
            let preflight = crate::services::preflight::ValueOutflowPreflight {
                require_restore_reconciled: true,
                check_known_offender_dids: &[],
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: None,
                preverified_anchor_manifest: None,
            };
            let outflow_allowed = crate::services::preflight::run_value_outflow_preflight(
                state, service, password, &preflight,
            )
            .is_ok()
                && matches!(service.get_seal_lock_reason(password), Ok(None));
            Ok(TickCollectOutcome::Ready(TickScanContext {
                anchors_to_check: anchors,
                offenders,
                known_source_prio_by_url,
                own_write_url_norm,
                outflow_allowed,
            }))
        },
    )? {
        TickCollectOutcome::Early => Ok(None),
        TickCollectOutcome::Ready(ctx) => Ok(Some(ctx)),
    }
}

async fn resume_anchor_active_rotation(
    env: RotationEnv<'_>,
    anchor_id: [u8; 32],
    anchor_hex: &str,
    manifest: AnchorManifest,
    phase: StoredRotationPhase,
) -> Result<(), FrontendError> {
    let step_result = drive_active_rotation(env, anchor_id, manifest, phase).await;
    env.state.with_session_required(
        env.session,
        "Wallet session changed after driving active L2 rotation",
        |service| {
            let mut lc = load_lifecycle_state(service, env.password)?;
            let entry = lc
                .anchors
                .entry(anchor_hex.to_string())
                .or_insert_with(|| StoredAnchorHealth::new(anchor_hex.to_string()));
            match &step_result {
                Ok(outcome) => {
                    apply_rotation_step_outcome(entry, Ok(outcome));
                }
                Err(err) => {
                    apply_rotation_step_outcome(entry, Err(err.message.as_str()));
                }
            }
            save_lifecycle_state(service, &lc, env.password)?;
            if step_result.is_ok() {
                env.state
                    .mutate_internal_lifecycle(service, env.password, |ilc| {
                        ilc.l2_anchor_last_checked_secs
                            .insert(anchor_hex.to_string(), env.now_secs);
                    })
                    .map_err(FrontendError::from)?;
            }
            Ok(())
        },
    )
}

#[allow(clippy::too_many_arguments)]
async fn probe_anchor_committee_health(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    internal_lc: &mut InternalLifecycleState,
    offenders: &ServerOffenderList,
    manifest: &AnchorManifest,
    anchor_hex: &str,
    is_guarantor: bool,
    now_secs: u64,
    password: Option<&str>,
) -> AnchorHealthProbeReport {
    let mut unhealthy_now: HashSet<String> = HashSet::new();
    let mut revoked_now: HashSet<String> = HashSet::new();
    let mut probe_cache_deltas: Vec<FrontendLockServerProbeResult> = Vec::new();
    let mut reported_creator_activities: Vec<u64> = Vec::new();

    for srv in &manifest.servers {
        let lock_hex = hex::encode(srv.lock_pub);
        if is_server_key_revoked(offenders, &srv.lock_pub, Some(&srv.admin_pub)) {
            revoked_now.insert(lock_hex);
            continue;
        }
        let (mut active_write_url, _) = resolve_server_locator(srv, &internal_lc.l2_probe_cache);
        let admin_hex = hex::encode(srv.admin_pub);
        let mut is_healthy_now = false;
        match sync_client::fetch_sync_info(client, &active_write_url).await {
            Ok(info) => {
                if let Some(ref rev) = info.revocation {
                    if let Some(relocated_probe) = try_follow_relocation_notice(
                        client,
                        &mut internal_lc.l2_probe_cache,
                        srv,
                        rev,
                    )
                    .await
                    {
                        probe_cache_deltas.push(relocated_probe);
                        active_write_url =
                            resolve_server_locator(srv, &internal_lc.l2_probe_cache).0;
                        is_healthy_now = true;
                    } else {
                        match classify_server_probe_info(
                            &info,
                            &lock_hex,
                            &admin_hex,
                            &active_write_url,
                            now_secs,
                        ) {
                            ServerProbeOutcome::Healthy => {
                                is_healthy_now = true;
                            }
                            ServerProbeOutcome::Unhealthy => {
                                unhealthy_now.insert(lock_hex.clone());
                            }
                            ServerProbeOutcome::Revoked => {
                                revoked_now.insert(lock_hex.clone());
                            }
                        }
                    }
                } else {
                    match classify_server_probe_info(
                        &info,
                        &lock_hex,
                        &admin_hex,
                        &active_write_url,
                        now_secs,
                    ) {
                        ServerProbeOutcome::Healthy => {
                            is_healthy_now = true;
                            if let Some(ref lock_info) = info.lock {
                                if let Some(ref del) = lock_info.delegation {
                                    if sync_client::verify_lock_delegation(
                                        &lock_hex,
                                        del,
                                        Some(&admin_hex),
                                    ) {
                                        let target_url = del.write_url.trim();
                                        let cur_cached = internal_lc
                                            .l2_probe_cache
                                            .get(&lock_hex)
                                            .and_then(|p| p.delegation.as_ref())
                                            .map(|d| d.issued_at)
                                            .unwrap_or(0);
                                        if del.issued_at > cur_cached
                                            && sync_client::validate_sync_url(target_url).is_ok()
                                            && sync_client::validate_sync_read_url(
                                                del.read_url.trim(),
                                            )
                                            .is_ok()
                                        {
                                            let updated_probe = sync_client::probe_lock_server(
                                                client,
                                                target_url,
                                                Some(&admin_hex),
                                            )
                                            .await;
                                            if validate_in_place_delegation_refresh(
                                                srv,
                                                del,
                                                &updated_probe,
                                                offenders,
                                            ) && upsert_verified_lock_probe(
                                                &mut internal_lc.l2_probe_cache,
                                                updated_probe.clone(),
                                            ) {
                                                probe_cache_deltas.push(updated_probe);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ServerProbeOutcome::Unhealthy => {
                            unhealthy_now.insert(lock_hex.clone());
                        }
                        ServerProbeOutcome::Revoked => {
                            revoked_now.insert(lock_hex.clone());
                        }
                    }
                }
            }
            Err(_) => {
                unhealthy_now.insert(lock_hex);
            }
        }

        if is_guarantor && is_healthy_now {
            if let Ok(Some(st)) =
                sync_client::get_lock_freeze_status(client, &active_write_url, anchor_hex).await
            {
                if let Some(act) = st.last_creator_activity_secs {
                    reported_creator_activities.push(act);
                }
            }
        }
    }

    let last_creator_activity_secs = compute_quorum_creator_activity_secs(
        manifest
            .latest_creator_activity_secs()
            .unwrap_or(manifest.issued_at_ms / 1_000),
        &reported_creator_activities,
        manifest.threshold,
        now_secs,
    );

    if !probe_cache_deltas.is_empty() {
        let _ = state.mutate_internal_lifecycle_for_session(session, password, |lc| {
            let mut changed = false;
            for probe in probe_cache_deltas {
                changed |= upsert_verified_lock_probe(&mut lc.l2_probe_cache, probe);
            }
            changed
        });
    }

    AnchorHealthProbeReport {
        unhealthy_now,
        revoked_now,
        last_creator_activity_secs,
    }
}

type AnchorAuthorityKeys = (Option<SigningKey>, Option<(u8, SigningKey)>);

fn derive_anchor_authority_keys(
    state: &AppState,
    session: &crate::session::SessionToken,
    anchor_hex: &str,
    has_creator: bool,
    g_role_opt: Option<&StoredCosignerRole>,
    password: Option<&str>,
) -> Result<AnchorAuthorityKeys, FrontendError> {
    state.with_session_required(
        session,
        "Wallet session changed before deriving L2 rotation authority keys",
        |service| {
            service
                .with_authorized_identity(
                    human_money_core::AccessMode::DailyPay,
                    password,
                    |w, id| {
                        let c_sk = if has_creator {
                            w.profile
                                .l2_anchor_nonces
                                .get(anchor_hex)
                                .and_then(|h| hex::decode(h).ok())
                                .and_then(|b| {
                                    l2_gateway::derive_anchor_mig_signing_key(id, &b).ok()
                                })
                        } else {
                            None
                        };
                        let g_sk = g_role_opt.and_then(|r| {
                            let nb = hex::decode(&r.context_nonce_hex).ok()?;
                            let sk = l2_rotation::derive_cosigner_mig_signing_key(id, &nb).ok()?;
                            Some((r.cosigner_index, sk))
                        });
                        (c_sk, g_sk)
                    },
                )
                .map_err(FrontendError::from)
        },
    )
}

#[allow(clippy::too_many_arguments)]
async fn evaluate_and_initiate_anchor_rotation(
    env: RotationEnv<'_>,
    anchor_id: [u8; 32],
    anchor_hex: &str,
    manifest: &AnchorManifest,
    failed_lock_pubs: &HashSet<LockPubKey>,
    creator_sk_opt: Option<SigningKey>,
    guarantor_sk_opt: Option<(u8, SigningKey)>,
    last_creator_activity_secs: u64,
    ctx: &TickScanContext,
) -> Result<(), FrontendError> {
    if failed_lock_pubs.is_empty() {
        if manifest.authority.cosigner_mig_pubs.is_empty() && manifest.servers.len() < 3 {
            if let Some(ref c_sk) = creator_sk_opt {
                if let Some(growth_prop) = select_auto_growth_proposal(
                    anchor_id,
                    manifest,
                    c_sk,
                    env.security_policy,
                    env.lifecycle,
                    &ctx.offenders,
                    &ctx.known_source_prio_by_url,
                    ctx.own_write_url_norm.as_deref(),
                    env.now_secs,
                ) {
                    initiate_rotation_proposal(env, anchor_id, anchor_hex, manifest, growth_prop)
                        .await?;
                }
            }
        }
        return Ok(());
    }

    let guarantor_tuple = guarantor_sk_opt
        .as_ref()
        .map(|(idx, sk)| (*idx, sk, last_creator_activity_secs));

    if let Some(proposal) = select_rotation_proposal(
        anchor_id,
        manifest,
        failed_lock_pubs,
        creator_sk_opt.as_ref(),
        guarantor_tuple,
        env.security_policy,
        env.lifecycle,
        &ctx.offenders,
        env.now_secs,
    ) {
        initiate_rotation_proposal(env, anchor_id, anchor_hex, manifest, proposal).await?;
    }

    Ok(())
}

/// Executes one health check, guarantor-veto scan, and crash-resumable rotation step using `now_secs`
/// without building a frontend status DTO (used by background ticks).
pub(crate) async fn run_lifecycle_tick_core(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    now_secs: u64,
    force: bool,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    let (security_policy, mut internal_lc) = state.with_session_required(
        session,
        "Wallet session changed before starting L2 lifecycle tick",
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

    // 1. Online Co-Signer & Creator Automatic Veto checks (§5.4 / PLAN-03)
    check_cosigner_vetoes(state, session, client, now_secs, password).await?;
    check_creator_vetoes(state, session, client, now_secs, password).await?;

    // 2. Collect tracked anchors
    let Some(ctx) = collect_lifecycle_tick_anchors(
        state,
        session,
        &security_policy,
        now_secs,
        force,
        password,
    )?
    else {
        return Ok(());
    };

    for (anchor_hex, manifest, g_role_opt, has_creator) in &ctx.anchors_to_check {
        let Ok(anchor_id) = decode_hex_fixed::<32>(anchor_hex) else {
            continue;
        };

        let existing_phase = state.with_session_required(
            session,
            "Wallet session changed during L2 lifecycle tick",
            |service| {
                let lc = load_lifecycle_state(service, password)?;
                Ok(lc
                    .anchors
                    .get(anchor_hex)
                    .and_then(|h| h.active_rotation.clone()))
            },
        )?;

        // Resume active crash-safe rotation phase if any
        if let Some(phase) = existing_phase {
            resume_anchor_active_rotation(
                RotationEnv {
                    state,
                    session,
                    security_policy: &security_policy,
                    lifecycle: &internal_lc,
                    client,
                    now_secs,
                    password,
                },
                anchor_id,
                anchor_hex,
                manifest.clone(),
                phase,
            )
            .await?;
            continue;
        }

        // Probe health of every server in manifest.servers (relocation-aware)
        let probe_report = probe_anchor_committee_health(
            state,
            session,
            client,
            &mut internal_lc,
            &ctx.offenders,
            manifest,
            anchor_hex,
            g_role_opt.is_some(),
            now_secs,
            password,
        )
        .await;

        // Update hysteresis state and collect servers triggering rotation.
        // Record `l2_anchor_last_checked_secs` in DeviceState; write `STORE_L2_LIFECYCLE` (`Sealed`)
        // only when durable L2 lifecycle fields actually changed (`lc != lc_before`).
        let failed_lock_pubs: HashSet<LockPubKey> = state.with_session_required(
            session,
            "Wallet session changed after probing anchor servers",
            |service| {
                state
                    .mutate_internal_lifecycle(service, password, |ilc| {
                        ilc.l2_anchor_last_checked_secs
                            .insert(anchor_hex.clone(), now_secs);
                    })
                    .map_err(FrontendError::from)?;
                let mut lc = load_lifecycle_state(service, password)?;
                let lc_before = lc.clone();
                let had_entry = lc.anchors.contains_key(anchor_hex);
                let mut candidate = lc
                    .anchors
                    .get(anchor_hex)
                    .cloned()
                    .unwrap_or_else(|| StoredAnchorHealth::new(anchor_hex.clone()));
                let failed = apply_health_observations_and_collect_demotions(
                    &mut candidate,
                    &probe_report.unhealthy_now,
                    &probe_report.revoked_now,
                    now_secs,
                );
                if had_entry || candidate != StoredAnchorHealth::new(anchor_hex.clone()) {
                    lc.anchors.insert(anchor_hex.clone(), candidate);
                }
                if lc != lc_before {
                    save_lifecycle_state(service, &lc, password)?;
                }
                Ok(failed)
            },
        )?;

        // Derive signing authority keys if present in wallet (strictly gated on DailyPay)
        let (creator_sk_opt, guarantor_sk_opt) = derive_anchor_authority_keys(
            state,
            session,
            anchor_hex,
            *has_creator,
            g_role_opt.as_ref(),
            password,
        )?;

        if !ctx.outflow_allowed {
            continue;
        }

        evaluate_and_initiate_anchor_rotation(
            RotationEnv {
                state,
                session,
                security_policy: &security_policy,
                lifecycle: &internal_lc,
                client,
                now_secs,
                password,
            },
            anchor_id,
            anchor_hex,
            manifest,
            &failed_lock_pubs,
            creator_sk_opt,
            guarantor_sk_opt,
            probe_report.last_creator_activity_secs,
            &ctx,
        )
        .await?;
    }

    Ok(())
}

/// Executes one health check, guarantor-veto scan, and crash-resumable rotation step using `now_secs`,
/// returning the refreshed frontend status DTO.
#[cfg(test)]
pub(crate) async fn run_lifecycle_tick_with_now(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    now_secs: u64,
    force: bool,
    password: Option<&str>,
) -> Result<FrontendL2LifecycleStatusDto, FrontendError> {
    run_lifecycle_tick_core(state, session, client, now_secs, force, password).await?;
    state.with_session_required(
        session,
        "Wallet session changed before completing L2 lifecycle status",
        |service| {
            let lc = load_lifecycle_state(service, password)?;
            build_status_dto(state, service, &lc, password)
        },
    )
}

#[cfg(test)]
pub(crate) fn build_status_dto(
    state: &AppState,
    service: &mut human_money_core::app_service::AppService,
    lc: &StoredL2LifecycleState,
    password: Option<&str>,
) -> Result<FrontendL2LifecycleStatusDto, FrontendError> {
    let offenders = state.get_or_load_server_offender_list(service, password)?;
    let internal_lc = state
        .get_or_load_internal_lifecycle(service, password)
        .map_err(FrontendError::from)?;
    let anchors: Vec<FrontendAnchorLifecycleDto> = service
        .with_wallet(|w| {
            w.profile
                .l2_anchor_manifests
                .iter()
                .map(|(aid, m)| {
                    let health = lc.anchors.get(aid);
                    let (phase_label, eff) = match health.and_then(|h| h.active_rotation.as_ref()) {
                        Some(StoredRotationPhase::Proposed {
                            effective_at_secs, ..
                        }) => (Some("proposed".to_string()), Some(*effective_at_secs)),
                        Some(StoredRotationPhase::Imported { .. }) => {
                            (Some("imported".to_string()), None)
                        }
                        None => (None, None),
                    };
                    FrontendAnchorLifecycleDto {
                        anchor_id: aid.clone(),
                        revision: m.revision,
                        reduced_guarantor_protection: m
                            .has_reduced_cosigner_protection()
                            .unwrap_or(false),
                        unhealthy_servers: health
                            .map(|h| h.unhealthy_since_by_lock_pub.keys().cloned().collect())
                            .unwrap_or_default(),
                        revoked_servers: health
                            .map(|h| h.revoked_lock_pubs.iter().cloned().collect())
                            .unwrap_or_default(),
                        active_rotation_phase: phase_label,
                        effective_at_secs: eff,
                        last_checked_secs: internal_lc
                            .l2_anchor_last_checked_secs
                            .get(aid)
                            .copied()
                            .unwrap_or(0),
                        last_error: health.and_then(|h| h.last_error.clone()),
                    }
                })
                .collect()
        })
        .map_err(FrontendError::from)?;

    Ok(FrontendL2LifecycleStatusDto {
        last_tick_secs: internal_lc.l2_last_tick_secs,
        tracked_anchors_count: anchors.len(),
        guarantor_roles_count: lc.cosigner_roles.len(),
        server_offenders_count: offenders.records.len(),
        auto_vetoes_sent: lc.auto_vetoes_sent,
        last_veto_reason: lc.last_veto_reason.clone(),
        anchors,
    })
}

pub(crate) async fn maybe_run_background_lifecycle_tick(state: &AppState) {
    let session = {
        let Ok(mut service) = state.service.lock() else {
            return;
        };
        if !service.is_wallet_unlocked()
            || !service.is_session_active()
            || service
                .require_access_mode(human_money_core::AccessMode::DailyPay, None)
                .is_err()
        {
            return;
        }
        let Ok(session) = state.session_token_for_service(&service) else {
            return;
        };
        let internal_lc = match state.get_or_load_internal_lifecycle(&mut service, None) {
            Ok(lc) => lc,
            Err(e) => {
                log::debug!(
                    "Background L2 lifecycle tick skipped (internal lifecycle load error): {}",
                    e
                );
                return;
            }
        };
        let now_secs = sync_client::current_unix_timestamp();
        if now_secs.saturating_sub(internal_lc.l2_last_tick_secs) < HEALTH_CHECK_INTERVAL_SECS {
            return;
        }
        session
    };
    let client = sync_client::create_sync_probe_client();
    let now_secs = sync_client::current_unix_timestamp();
    if let Err(err) = run_lifecycle_tick_core(state, &session, &client, now_secs, false, None).await
    {
        log::debug!(
            "Background L2 lifecycle tick skipped/failed: {}",
            err.message
        );
    }
}
