//! Sync Lock committee HTTP fan-out, connection pre-warming, and Sybil folding helpers.
//!
//! Core owns durable intent state and signature verification; this module handles bounded
//! transport fan-out and correlation folding only.

use std::collections::HashSet;
use std::time::Duration;

use human_money_core::humoco_proto::{
    causal::LockEntry,
    manifest::{AnchorManifest, ServerEntry},
    types::{LockPubKey, LockReceipt, LockReceiptKind},
    EquivocationProof,
};
use human_money_core::models::layer2_api::SyncLockBatchRequest;
use serde::Serialize;

use crate::sync_client::{self, SyncLockBatchOutcome};

/// Per-server fan-out status DTO returned to callers after outbound dispatch.
#[derive(Debug, Clone, serde::Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentDispatchObservation {
    pub local_instance_id: String,
    pub status: String,
    pub http_status: Option<u16>,
}

/// Result of dispatching a voucher's `SyncLockBatchRequest` payloads across a Sync Lock committee.
#[derive(Debug, Clone, Default)]
pub struct CommitteeDispatchResult {
    pub receipts: Vec<LockReceipt>,
    pub competing_entries: Vec<LockEntry>,
    pub http_statuses: Vec<(LockPubKey, Option<u16>)>,
    pub rejected_errors: Vec<(LockPubKey, u16, String)>,
    pub transport_errors: Vec<(LockPubKey, String)>,
    pub pending_retries: Vec<(ServerEntry, SyncLockBatchRequest)>,
    pub epoch_frozen_manifests: Vec<AnchorManifest>,
    pub had_epoch_frozen: bool,
    pub had_retention_expired: bool,
    pub revoked_notices: Vec<(LockPubKey, sync_client::SyncRevocationNotice)>,
    pub equivocation_proofs: Vec<EquivocationProof>,
}

/// Candidate lock server metadata considered for Sybil folding (`assemble_anchor_template` & Bürgen-Check).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SybilServerCandidate {
    pub write_url: String,
    pub lock_pub: LockPubKey,
    pub admin_pub: Option<[u8; 32]>,
    pub asn: Option<u32>,
}

/// Extracts a normalized registrable domain key for Sybil folding (IP literals stay distinct by host,
/// loopback addresses retain their port in dev/test mode, DNS hosts collapse to their last 2 labels).
pub fn extract_registrable_domain(raw_url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw_url.trim()).ok()?;
    let host = parsed
        .host_str()?
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if ip.is_loopback() {
            return Some(format!(
                "{}:{}",
                host,
                parsed.port_or_known_default().unwrap_or(0)
            ));
        }
        return Some(host);
    }
    if host == "localhost" || host.ends_with(".localhost") {
        return Some(format!(
            "{}:{}",
            host,
            parsed.port_or_known_default().unwrap_or(0)
        ));
    }
    let parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 3 {
        let last_two = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
        const TWO_LEVEL_CCTLDS: &[&str] = &[
            "co.uk", "org.uk", "ac.uk", "com.au", "net.au", "co.jp", "ne.jp", "co.nz", "com.br",
            "co.za", "gv.at", "co.at", "or.at", "com.cn", "co.in", "com.mx",
        ];
        if TWO_LEVEL_CCTLDS.contains(&last_two.as_str()) {
            return Some(format!("{}.{}", parts[parts.len() - 3], last_two));
        }
    }
    if parts.len() >= 2 {
        Some(format!(
            "{}.{}",
            parts[parts.len() - 2],
            parts[parts.len() - 1]
        ))
    } else {
        Some(host)
    }
}

/// Folds committee server candidates sharing the same `lock_pub`, `admin_pub`, registrable domain,
/// or optional AS number (`asn`) so correlated servers count at most once against quorum safety.
pub fn sybil_fold_committee(candidates: &[SybilServerCandidate]) -> Vec<SybilServerCandidate> {
    let mut seen_lock_pubs: HashSet<LockPubKey> = HashSet::new();
    let mut seen_admin_pubs: HashSet<[u8; 32]> = HashSet::new();
    let mut seen_domains: HashSet<String> = HashSet::new();
    let mut seen_asns: HashSet<u32> = HashSet::new();
    let mut folded = Vec::new();

    for cand in candidates {
        if seen_lock_pubs.contains(&cand.lock_pub) {
            continue;
        }
        if let Some(admin) = cand.admin_pub {
            if seen_admin_pubs.contains(&admin) {
                continue;
            }
        }
        let Some(domain_key) = extract_registrable_domain(&cand.write_url) else {
            continue;
        };
        if seen_domains.contains(&domain_key) {
            continue;
        }
        if let Some(asn) = cand.asn {
            if seen_asns.contains(&asn) {
                continue;
            }
        }

        seen_lock_pubs.insert(cand.lock_pub);
        if let Some(admin) = cand.admin_pub {
            seen_admin_pubs.insert(admin);
        }
        seen_domains.insert(domain_key);
        if let Some(asn) = cand.asn {
            seen_asns.insert(asn);
        }
        folded.push(cand.clone());
    }

    folded
}

/// Warms DNS/TCP/TLS connections and checks `?info` readiness across Sync Lock URLs.
pub async fn prewarm_lock_urls(client: &reqwest::Client, write_urls: &[String]) {
    let unique: Vec<String> = write_urls
        .iter()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    if unique.is_empty() {
        return;
    }

    let mut join_set = tokio::task::JoinSet::new();
    for url in unique {
        let c = client.clone();
        join_set.spawn(async move {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                sync_client::fetch_sync_info(&c, &url),
            )
            .await;
        });
    }
    while join_set.join_next().await.is_some() {}
}

/// Fans out pre-built per-server `SyncLockBatchRequest` payloads in parallel across a committee
/// within a bounded per-server timeout.
///
/// Collects all verified HTTP responses within `per_server_timeout`, keeps any competing 701-byte
/// `LockEntry` returned with `ConflictSeen`, and lists timed-out / failed servers in `pending_retries`
/// so callers can fire background catch-up completion without stalling healthy checkouts.
pub async fn dispatch_lock_committee_batches(
    client: &reqwest::Client,
    requests: &[(ServerEntry, SyncLockBatchRequest)],
    per_server_timeout: Duration,
    probe_cache: &std::collections::BTreeMap<String, sync_client::FrontendLockServerProbeResult>,
) -> CommitteeDispatchResult {
    let mut join_set = tokio::task::JoinSet::new();
    for (server, req) in requests {
        let c = client.clone();
        let srv = server.clone();
        let (target_write_url, _) =
            crate::services::common::resolve_server_locator(&srv, probe_cache);
        let payload = req.clone();
        join_set.spawn(async move {
            let outcome = tokio::time::timeout(
                per_server_timeout,
                sync_client::post_lock_batch(&c, &target_write_url, &payload),
            )
            .await;
            (srv, payload, outcome)
        });
    }

    let mut results = Vec::with_capacity(requests.len());
    while let Some(res) = join_set.join_next().await {
        if let Ok(item) = res {
            results.push(item);
        }
    }
    let mut out = CommitteeDispatchResult::default();

    for (server, req, wrapped) in results {
        match wrapped {
            Ok(Ok(SyncLockBatchOutcome::Response { status_code, body })) => {
                out.http_statuses.push((server.lock_pub, Some(status_code)));
                let mut expected_entries: Vec<([u8; 32], [u8; 32], [u8; 32])> =
                    Vec::with_capacity(req.entries.len());
                let mut requested_slots: HashSet<[u8; 32]> =
                    HashSet::with_capacity(req.entries.len());
                for hex_str in &req.entries {
                    if let Ok(wire) = human_money_core::humoco_proto::decode_hex_fixed::<
                        { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                    >(hex_str)
                    {
                        if let Ok(entry) = LockEntry::from_wire_bytes(&wire) {
                            if let Ok(eh) = entry.entry_hash() {
                                requested_slots.insert(entry.slot);
                                expected_entries.push((entry.slot, entry.child_lock, eh));
                            }
                        }
                    }
                }

                let final_slot = expected_entries.last().map(|(s, _, _)| *s);
                let expected_manifest_meta = req
                    .manifest
                    .as_ref()
                    .map(|m| (m.retain_until_quarter, m.revision));
                let max_receipts = req.entries.len().saturating_mul(2).clamp(2, 64);
                let mut seen_server_receipts: HashSet<([u8; 32], [u8; 32], [u8; 32])> =
                    HashSet::new();
                let mut covered_requested_slots: HashSet<[u8; 32]> = HashSet::new();
                let mut healed_ancestor_conflicts: Vec<([u8; 32], u16, u64)> = Vec::new();
                let mut final_slot_first_write_meta: Option<(u16, u64)> = None;
                let mut valid_first_writes_for_equiv: Vec<LockReceipt> = Vec::new();
                for receipt in body.receipts.into_iter().take(max_receipts) {
                    if matches!(receipt.kind, LockReceiptKind::ConflictSeen) {
                        // A healed ancestor ConflictSeen settles that non-final slot for retry purposes
                        // ONLY if the same server also returns a matching FirstWrite for the final slot;
                        // never push ancestor ConflictSeen into `out.receipts` or `valid_first_writes_for_equiv`.
                        if receipt.lock_pub == server.lock_pub
                            && receipt.bucket == req.bucket
                            && receipt.recipient_nonce == req.recipient_nonce
                            && requested_slots.contains(&receipt.slot)
                            && Some(receipt.slot) != final_slot
                            && expected_manifest_meta.is_none_or(|(rq, rev)| {
                                receipt.retain_until_quarter == rq
                                    && receipt.manifest_revision == rev
                            })
                            && receipt.verify_signature()
                        {
                            healed_ancestor_conflicts.push((
                                receipt.slot,
                                receipt.retain_until_quarter,
                                receipt.manifest_revision,
                            ));
                        }
                        continue;
                    }
                    if !matches!(receipt.kind, LockReceiptKind::FirstWrite) {
                        continue;
                    }
                    if receipt.lock_pub != server.lock_pub
                        || receipt.bucket != req.bucket
                        || !requested_slots.contains(&receipt.slot)
                        || !receipt.verify_signature()
                    {
                        continue;
                    }
                    valid_first_writes_for_equiv.push(receipt.clone());
                    let matches_requested = expected_entries.iter().any(|&(s, c, eh)| {
                        s == receipt.slot && c == receipt.child_lock && eh == receipt.entry_hash
                    });
                    if receipt.recipient_nonce == req.recipient_nonce
                        && matches_requested
                        && seen_server_receipts.insert((
                            receipt.slot,
                            receipt.child_lock,
                            receipt.entry_hash,
                        ))
                    {
                        covered_requested_slots.insert(receipt.slot);
                        if Some(receipt.slot) == final_slot
                            && expected_manifest_meta.is_none_or(|(rq, rev)| {
                                receipt.retain_until_quarter == rq
                                    && receipt.manifest_revision == rev
                            })
                        {
                            final_slot_first_write_meta =
                                Some((receipt.retain_until_quarter, receipt.manifest_revision));
                        }
                        out.receipts.push(receipt);
                    }
                }
                if let Some((final_rq, final_rev)) = final_slot_first_write_meta {
                    for (slot, rq, rev) in healed_ancestor_conflicts {
                        if rq == final_rq && rev == final_rev {
                            covered_requested_slots.insert(slot);
                        }
                    }
                }
                if let Some(proof) = human_money_core::services::l2_gateway::detect_equivocation(
                    &valid_first_writes_for_equiv,
                ) {
                    out.equivocation_proofs.push(proof);
                }

                let mut had_verified_conflict = false;
                if let Some(conflict) = body.conflict {
                    let valid_receipt = conflict.receipt.verify_signature()
                        && conflict.receipt.lock_pub == server.lock_pub
                        && conflict.receipt.bucket == req.bucket
                        && conflict.receipt.slot == conflict.slot
                        && requested_slots.contains(&conflict.slot)
                        && matches!(conflict.receipt.kind, LockReceiptKind::ConflictSeen)
                        && conflict.receipt.recipient_nonce == req.recipient_nonce;
                    if valid_receipt {
                        if let Ok(entry) = human_money_core::humoco_proto::decode_hex_fixed::<
                            { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                        >(&conflict.competing_entry)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| {
                            LockEntry::from_wire_bytes(&bytes).map_err(|e| e.to_string())
                        }) {
                            let entry_matches_receipt = entry.slot == conflict.receipt.slot
                                && entry.child_lock == conflict.receipt.child_lock
                                && entry.entry_hash().ok() == Some(conflict.receipt.entry_hash);
                            if entry_matches_receipt {
                                out.receipts.push(conflict.receipt);
                                out.competing_entries.push(entry);
                                // No need to retry a slot already settled by verified ConflictSeen
                                had_verified_conflict = true;
                            }
                        }
                    }
                }
                let had_server_receipt = had_verified_conflict
                    || (!requested_slots.is_empty()
                        && covered_requested_slots.len() == requested_slots.len());
                if !had_server_receipt {
                    out.pending_retries.push((server, req));
                }
            }
            Ok(Ok(SyncLockBatchOutcome::EpochFrozen {
                status_code,
                error,
                latest_manifest,
            })) => {
                out.http_statuses.push((server.lock_pub, Some(status_code)));
                out.had_epoch_frozen = true;
                if let Some(m) = latest_manifest {
                    out.epoch_frozen_manifests.push(*m);
                }
                out.rejected_errors
                    .push((server.lock_pub, status_code, error));
            }
            Ok(Ok(SyncLockBatchOutcome::Revoked {
                status_code,
                notice,
            })) => {
                out.http_statuses.push((server.lock_pub, Some(status_code)));
                if let Some(n) = notice {
                    out.revoked_notices.push((server.lock_pub, *n));
                }
                out.rejected_errors
                    .push((server.lock_pub, status_code, "revoked".to_string()));
            }
            Ok(Ok(SyncLockBatchOutcome::RetentionExpired { status_code, error })) => {
                out.http_statuses.push((server.lock_pub, Some(status_code)));
                out.had_retention_expired = true;
                out.rejected_errors
                    .push((server.lock_pub, status_code, error));
            }
            Ok(Ok(SyncLockBatchOutcome::Rejected { status_code, error })) => {
                out.http_statuses.push((server.lock_pub, Some(status_code)));
                out.rejected_errors
                    .push((server.lock_pub, status_code, error));
            }
            Ok(Err(err)) => {
                out.http_statuses.push((server.lock_pub, err.http_status()));
                out.transport_errors
                    .push((server.lock_pub, err.to_string()));
                out.pending_retries.push((server, req));
            }
            Err(_) => {
                out.http_statuses.push((server.lock_pub, None));
                out.transport_errors
                    .push((server.lock_pub, "Lock batch request timed out".to_string()));
                out.pending_retries.push((server, req));
            }
        }
    }

    out
}

pub fn is_missing_parent_422(status: u16, error: &str) -> bool {
    status == 422
        && (error == human_money_core::humoco_proto::LOCK_ERR_MISSING_PARENT
            || error.contains(human_money_core::humoco_proto::LOCK_ERR_MISSING_PARENT)
            || error.contains("parent_not_found"))
}

fn entry_slot_from_wire_hex(wire_hex: &str) -> Option<[u8; 32]> {
    let wire = human_money_core::humoco_proto::decode_hex_fixed::<
        { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
    >(wire_hex)
    .ok()?;
    LockEntry::from_wire_bytes(&wire).ok().map(|e| e.slot)
}

fn batch_starts_after_root(req: &SyncLockBatchRequest) -> bool {
    let Some(first_hex) = req.entries.first() else {
        return false;
    };
    let Ok(wire) = human_money_core::humoco_proto::decode_hex_fixed::<
        { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
    >(first_hex) else {
        return false;
    };
    LockEntry::from_wire_bytes(&wire).is_ok_and(|e| e.depth > 0)
}

fn merge_dispatch_results(dst: &mut CommitteeDispatchResult, src: CommitteeDispatchResult) {
    dst.rejected_errors.extend(src.rejected_errors);
    dst.receipts.extend(src.receipts);
    dst.competing_entries.extend(src.competing_entries);
    dst.http_statuses.extend(src.http_statuses);
    dst.transport_errors.extend(src.transport_errors);
    dst.pending_retries.extend(src.pending_retries);
    dst.epoch_frozen_manifests
        .extend(src.epoch_frozen_manifests);
    dst.revoked_notices.extend(src.revoked_notices);
    dst.equivocation_proofs.extend(src.equivocation_proofs);
    dst.had_epoch_frozen |= src.had_epoch_frozen;
    dst.had_retention_expired |= src.had_retention_expired;
}

/// Updates `dispatch.pending_retries` after a targeted subset of `retried_pubs` ran again,
/// preserving pending retries for any servers that were NOT part of the targeted retry batch.
pub fn replace_retried_pending_retries(
    dispatch: &mut CommitteeDispatchResult,
    retried_pubs: &HashSet<LockPubKey>,
    new_retries: Vec<(ServerEntry, SyncLockBatchRequest)>,
) {
    dispatch
        .pending_retries
        .retain(|(srv, _)| !retried_pubs.contains(&srv.lock_pub));
    dispatch.pending_retries.extend(new_retries);
}

fn update_active_locks_after_wave(
    active_locks: &mut HashSet<LockPubKey>,
    step_res: &CommitteeDispatchResult,
) {
    for (lp, _, _) in &step_res.rejected_errors {
        active_locks.remove(lp);
    }
    for (lp, _) in &step_res.transport_errors {
        active_locks.remove(lp);
    }
    for (srv, _) in &step_res.pending_retries {
        active_locks.remove(&srv.lock_pub);
    }
    for ce in &step_res.competing_entries {
        for r in step_res.receipts.iter().filter(|r| {
            r.slot == ce.slot
                && matches!(
                    r.kind,
                    human_money_core::humoco_proto::types::LockReceiptKind::ConflictSeen
                )
        }) {
            active_locks.remove(&r.lock_pub);
        }
    }
    if step_res.had_epoch_frozen {
        active_locks.clear();
    }
}

/// Dispatches ordered `<= 64`-entry wave chunks sequentially per committee server.
/// Earlier waves establish causal parents before later waves execute.
pub async fn dispatch_lock_committee_wave_chunks(
    client: &reqwest::Client,
    waves: &[Vec<(ServerEntry, SyncLockBatchRequest)>],
    timeout: Duration,
    probe_cache: &std::collections::BTreeMap<
        String,
        crate::sync_client::FrontendLockServerProbeResult,
    >,
) -> CommitteeDispatchResult {
    if waves.is_empty() {
        return CommitteeDispatchResult::default();
    }
    if waves.len() == 1 {
        return dispatch_lock_committee_batches(client, &waves[0], timeout, probe_cache).await;
    }

    let mut aggregate = CommitteeDispatchResult::default();
    let mut active_locks: HashSet<LockPubKey> =
        waves[0].iter().map(|(srv, _)| srv.lock_pub).collect();

    for wave in waves {
        if active_locks.is_empty() {
            break;
        }
        let step_reqs: Vec<(ServerEntry, SyncLockBatchRequest)> = wave
            .iter()
            .filter(|(srv, _)| active_locks.contains(&srv.lock_pub))
            .cloned()
            .collect();
        if step_reqs.is_empty() {
            break;
        }
        let step_res =
            dispatch_lock_committee_batches(client, &step_reqs, timeout, probe_cache).await;
        update_active_locks_after_wave(&mut active_locks, &step_res);
        merge_dispatch_results(&mut aggregate, step_res);
    }

    aggregate
}

/// Performs a bounded hop-0 catch-up retry in chunks of up to 64 entries for lagging servers that
/// returned HTTP `422` (`missing_parent` / `parent_not_found`) on a delta batch starting at `depth > 0`.
pub async fn retry_422_missing_parent_from_hop0(
    client: &reqwest::Client,
    timeout: Duration,
    probe_cache: &std::collections::BTreeMap<
        String,
        crate::sync_client::FrontendLockServerProbeResult,
    >,
    requests: &[(ServerEntry, SyncLockBatchRequest)],
    dispatch: &mut CommitteeDispatchResult,
    hop0_builder: impl FnOnce() -> Option<(
        Vec<String>,
        Vec<human_money_core::humoco_proto::types::QuorumCertificate>,
    )>,
) {
    let target_locks: HashSet<LockPubKey> = dispatch
        .rejected_errors
        .iter()
        .filter(|(_, status, err)| is_missing_parent_422(*status, err))
        .map(|(lp, _, _)| *lp)
        .collect();
    if target_locks.is_empty() {
        return;
    }
    let needs_hop0 = requests
        .iter()
        .any(|(s, r)| target_locks.contains(&s.lock_pub) && batch_starts_after_root(r));
    if !needs_hop0 {
        return;
    }
    let Some((hop0_entries, hop0_qcs)) = hop0_builder() else {
        return;
    };
    if hop0_entries.is_empty() {
        return;
    }

    let base_targets: Vec<(ServerEntry, SyncLockBatchRequest)> = requests
        .iter()
        .filter(|(s, r)| target_locks.contains(&s.lock_pub) && batch_starts_after_root(r))
        .cloned()
        .collect();
    if base_targets.is_empty() {
        return;
    }

    let mut active_locks: HashSet<LockPubKey> =
        base_targets.iter().map(|(s, _)| s.lock_pub).collect();
    dispatch.rejected_errors.retain(|(lp, status, err)| {
        !(active_locks.contains(lp) && is_missing_parent_422(*status, err))
    });

    for (wave_idx, chunk) in hop0_entries
        .chunks(human_money_core::services::l2_gateway::MAX_SYNC_LOCK_ENTRIES_PER_REQUEST)
        .enumerate()
    {
        if active_locks.is_empty() {
            break;
        }
        let wave_slots: HashSet<[u8; 32]> = chunk
            .iter()
            .filter_map(|hex| entry_slot_from_wire_hex(hex))
            .collect();
        let wave_reqs: Vec<(ServerEntry, SyncLockBatchRequest)> = base_targets
            .iter()
            .filter(|(s, _)| active_locks.contains(&s.lock_pub))
            .map(|(srv, orig_req)| {
                let active_rev = orig_req.manifest.as_ref().map(|m| m.revision);
                let mut req = orig_req.clone();
                if wave_idx > 0 {
                    req.manifest = None;
                    req.genesis_ticket = None;
                    req.known_head_receipt = None;
                }
                req.entries = chunk.to_vec();
                req.quorum_certificates.retain(|qc| {
                    (wave_slots.is_empty() || wave_slots.contains(&qc.slot))
                        && active_rev.is_none_or(|rev| qc.manifest_revision().ok() == Some(rev))
                });
                for qc in &hop0_qcs {
                    if (wave_slots.is_empty() || wave_slots.contains(&qc.slot))
                        && active_rev.is_none_or(|rev| qc.manifest_revision().ok() == Some(rev))
                        && !req.quorum_certificates.iter().any(|existing| {
                            existing.slot == qc.slot && existing.child_lock == qc.child_lock
                        })
                    {
                        req.quorum_certificates.push(qc.clone());
                    }
                }
                (srv.clone(), req)
            })
            .collect();

        let retry_res =
            dispatch_lock_committee_batches(client, &wave_reqs, timeout, probe_cache).await;
        update_active_locks_after_wave(&mut active_locks, &retry_res);
        merge_dispatch_results(dispatch, retry_res);
    }
}

/// Converts committee dispatch status into frontend-facing `IntentDispatchObservation` records.
pub fn summarize_intent_dispatch(
    local_instance_id: &str,
    res: &CommitteeDispatchResult,
) -> IntentDispatchObservation {
    let any_ok = res
        .http_statuses
        .iter()
        .any(|(_, s)| matches!(s, Some(200 | 201)));
    let any_conflict = !res.competing_entries.is_empty()
        || res
            .receipts
            .iter()
            .any(|r| matches!(r.kind, LockReceiptKind::ConflictSeen));
    let first_http = res.http_statuses.iter().find_map(|(_, s)| *s);

    let status = if any_conflict {
        "conflicted".to_string()
    } else if any_ok && res.pending_retries.is_empty() && res.rejected_errors.is_empty() {
        "confirmed".to_string()
    } else {
        "pending".to_string()
    };

    IntentDispatchObservation {
        local_instance_id: local_instance_id.to_string(),
        status,
        http_status: first_http,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use human_money_core::humoco_proto::manifest::NominatedBy;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        let mut header_end: Option<usize> = None;
        let mut content_len: usize = 0;

        loop {
            let n = stream.read(&mut buf).await.unwrap();
            assert!(n > 0, "expected non-empty HTTP request before EOF");
            raw.extend_from_slice(&buf[..n]);
            if header_end.is_none() {
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let end = pos + 4;
                    let headers_str = String::from_utf8_lossy(&raw[..end]);
                    content_len = headers_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    header_end = Some(end);
                }
            }
            if let Some(end) = header_end {
                if raw.len() >= end + content_len {
                    return raw;
                }
            }
        }
    }

    #[test]
    fn test_sybil_fold_committee_dedupes_domains_admins_and_asns() {
        let a1 = SybilServerCandidate {
            write_url: "https://s1.evil-host.example/sync.php".into(),
            lock_pub: [1u8; 32],
            admin_pub: Some([10u8; 32]),
            asn: Some(64500),
        };
        // Different URL, admin_pub, ASN, same lock_pub -> folded!
        let a1_dup_lock = SybilServerCandidate {
            write_url: "https://completely-different.example/sync.php".into(),
            lock_pub: [1u8; 32],
            admin_pub: Some([99u8; 32]),
            asn: Some(64555),
        };
        // Different lock_pub, different admin_pub, same registrable domain -> folded!
        let a2 = SybilServerCandidate {
            write_url: "https://s2.evil-host.example/sync.php".into(),
            lock_pub: [2u8; 32],
            admin_pub: Some([11u8; 32]),
            asn: Some(64501),
        };
        // Different domain, same admin_pub -> folded!
        let a3 = SybilServerCandidate {
            write_url: "https://unrelated.org/sync.php".into(),
            lock_pub: [3u8; 32],
            admin_pub: Some([10u8; 32]),
            asn: Some(64502),
        };
        // Different domain, different admin_pub, same ASN -> folded!
        let a4 = SybilServerCandidate {
            write_url: "https://another.org/sync.php".into(),
            lock_pub: [4u8; 32],
            admin_pub: Some([12u8; 32]),
            asn: Some(64500),
        };
        // Truly independent operator -> kept!
        let b1 = SybilServerCandidate {
            write_url: "https://honest.coop/sync.php".into(),
            lock_pub: [5u8; 32],
            admin_pub: Some([13u8; 32]),
            asn: Some(64599),
        };

        let folded = sybil_fold_committee(&[a1, a1_dup_lock, a2, a3, a4, b1]);
        assert_eq!(folded.len(), 2);
        assert_eq!(folded[0].lock_pub, [1u8; 32]);
        assert_eq!(folded[1].lock_pub, [5u8; 32]);
    }

    #[test]
    fn test_extract_registrable_domain_edge_cases() {
        assert_eq!(
            extract_registrable_domain("http://127.0.0.1:8080/sync.php").as_deref(),
            Some("127.0.0.1:8080")
        );
        assert_eq!(
            extract_registrable_domain("http://127.0.0.1/sync.php").as_deref(),
            Some("127.0.0.1:80")
        );
        assert_eq!(
            extract_registrable_domain("http://[::1]:9000/sync.php").as_deref(),
            Some("::1:9000")
        );
        assert_eq!(
            extract_registrable_domain("https://93.184.216.34:8443/sync.php").as_deref(),
            Some("93.184.216.34")
        );
        assert_eq!(
            extract_registrable_domain("https://[2001:db8::1]:8443/sync.php").as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(
            extract_registrable_domain("http://localhost:3000/sync.php").as_deref(),
            Some("localhost:3000")
        );
        assert_eq!(
            extract_registrable_domain("http://sub.localhost:3001/sync.php").as_deref(),
            Some("sub.localhost:3001")
        );
        assert_eq!(
            extract_registrable_domain("https://a.b.co.uk/sync.php").as_deref(),
            Some("b.co.uk")
        );
        assert_eq!(
            extract_registrable_domain("https://x.y.com.au/sync.php").as_deref(),
            Some("y.com.au")
        );
        assert_eq!(
            extract_registrable_domain("https://a.b.example.org/sync.php").as_deref(),
            Some("example.org")
        );
        assert_eq!(
            extract_registrable_domain("HTTPS://Sub.Example.ORG./sync.php").as_deref(),
            Some("example.org")
        );
        assert_eq!(
            extract_registrable_domain("http://intranet/sync.php").as_deref(),
            Some("intranet")
        );
        assert_eq!(extract_registrable_domain(""), None);
        assert_eq!(extract_registrable_domain("not-a-valid-url"), None);
    }

    #[test]
    fn test_summarize_intent_dispatch_states() {
        use human_money_core::humoco_proto::causal::{LockEntry, HOP_ENCRYPTED_PAYLOAD_LEN};

        let mut ok_200 = CommitteeDispatchResult::default();
        ok_200.http_statuses.push(([1u8; 32], Some(200)));
        let obs_200 = summarize_intent_dispatch("inst-200", &ok_200);
        assert_eq!(obs_200.local_instance_id, "inst-200");
        assert_eq!(obs_200.status, "confirmed");
        assert_eq!(obs_200.http_status, Some(200));

        let mut ok_201 = CommitteeDispatchResult::default();
        ok_201.http_statuses.push(([1u8; 32], Some(201)));
        let obs_201 = summarize_intent_dispatch("inst-201", &ok_201);
        assert_eq!(obs_201.status, "confirmed");
        assert_eq!(obs_201.http_status, Some(201));

        let mut conflict_entry = ok_200.clone();
        conflict_entry.competing_entries.push(LockEntry {
            slot: [1u8; 32],
            parent_slot: [0u8; 32],
            output_branch: 0,
            depth: 0,
            child_lock: [2u8; 32],
            sender_pubkey: [3u8; 32],
            receiver_pubkey_hash: [4u8; 32],
            change_pubkey_hash: None,
            causal_sig: [5u8; 64],
            root_mig_sig: None,
            encrypted_payload: [0u8; HOP_ENCRYPTED_PAYLOAD_LEN],
            pow_nonce: 0,
        });
        assert_eq!(
            summarize_intent_dispatch("inst-ce", &conflict_entry).status,
            "conflicted"
        );

        let mut conflict_receipt = CommitteeDispatchResult::default();
        conflict_receipt.receipts.push(LockReceipt {
            kind: LockReceiptKind::ConflictSeen,
            lock_pub: [1u8; 32],
            bucket: [2u8; 32],
            slot: [3u8; 32],
            child_lock: [4u8; 32],
            entry_hash: [5u8; 32],
            retain_until_quarter: 8159,
            manifest_revision: 1,
            write_seq: 1,
            bucket_head: [6u8; 32],
            recipient_nonce: [7u8; 32],
            sig: [0u8; 64],
        });
        assert_eq!(
            summarize_intent_dispatch("inst-cr", &conflict_receipt).status,
            "conflicted"
        );

        let adm_sk = SigningKey::from_bytes(&[8u8; 32]);
        let srv = crate::sync_client::signed_server_entry_for_test(
            "https://sync.example/sync.php",
            "https://sync.example/d",
            &adm_sk,
            [9u8; 32],
            NominatedBy::Creator,
        );
        let req = SyncLockBatchRequest {
            anchor_id: [1u8; 32],
            bucket: [2u8; 32],
            recipient_nonce: [3u8; 32],
            entries: vec![],
            manifest: None,
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: Vec::new(),
        };
        let mut with_retry = ok_200.clone();
        with_retry.pending_retries.push((srv, req));
        assert_eq!(
            summarize_intent_dispatch("inst-retry", &with_retry).status,
            "pending"
        );

        let mut with_rejected = ok_200;
        with_rejected
            .rejected_errors
            .push(([1u8; 32], 400, "bad".into()));
        assert_eq!(
            summarize_intent_dispatch("inst-rej", &with_rejected).status,
            "pending"
        );

        let mut mixed_none_500 = CommitteeDispatchResult::default();
        mixed_none_500.http_statuses.push(([1u8; 32], None));
        mixed_none_500.http_statuses.push(([2u8; 32], Some(500)));
        let obs_500 = summarize_intent_dispatch("inst-500", &mixed_none_500);
        assert_eq!(obs_500.status, "pending");
        assert_eq!(obs_500.http_status, Some(500));

        let obs_empty =
            summarize_intent_dispatch("inst-empty", &CommitteeDispatchResult::default());
        assert_eq!(obs_empty.status, "pending");
        assert_eq!(obs_empty.http_status, None);
    }

    #[tokio::test]
    async fn test_dispatch_lock_committee_batches_handles_partial_failure() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        use ed25519_dalek::Signer;
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let lock_pub = sk.verifying_key().to_bytes();

        let anchor_id = [1u8; 32];
        let bucket = [2u8; 32];
        let slot = [3u8; 32];
        let child_lock = [4u8; 32];
        let nonce = [6u8; 32];
        let req_entry = LockEntry {
            slot,
            parent_slot: [0u8; 32],
            output_branch: 0,
            depth: 0,
            child_lock,
            sender_pubkey: [11u8; 32],
            receiver_pubkey_hash: [12u8; 32],
            change_pubkey_hash: None,
            causal_sig: [13u8; 64],
            root_mig_sig: Some([14u8; 64]),
            encrypted_payload: [0u8;
                human_money_core::humoco_proto::causal::HOP_ENCRYPTED_PAYLOAD_LEN],
            pow_nonce: 0,
        };
        let req_entry_hex = req_entry.to_wire_hex().unwrap();
        let entry_hash = req_entry.entry_hash().unwrap();
        let mut receipt = LockReceipt {
            kind: LockReceiptKind::FirstWrite,
            lock_pub,
            bucket,
            slot,
            child_lock,
            entry_hash,
            retain_until_quarter: 8159,
            manifest_revision: 1,
            write_seq: 1,
            bucket_head: [9u8; 32],
            recipient_nonce: nonce,
            sig: [0u8; 64],
        };
        let digest = receipt.digest();
        receipt.sig = sk.sign(&digest).to_bytes();
        let resp_body = serde_json::json!({
            "status": "ok",
            "bucket": hex::encode(bucket),
            "retain_until_quarter": 8159,
            "receipts": [receipt],
            "conflict": null,
        })
        .to_string();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut stream).await;
            assert!(req.starts_with(b"POST "));
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(http.as_bytes()).await.unwrap();
        });

        let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);

        let adm1_sk = SigningKey::from_bytes(&[8u8; 32]);
        let adm2_sk = SigningKey::from_bytes(&[9u8; 32]);
        let srv1 = crate::sync_client::signed_server_entry_for_test(
            format!("http://127.0.0.1:{}/sync.php", addr.port()),
            format!("http://127.0.0.1:{}/d", addr.port()),
            &adm1_sk,
            lock_pub,
            NominatedBy::Creator,
        );
        let srv2 = crate::sync_client::signed_server_entry_for_test(
            format!("http://127.0.0.1:{}/sync.php", dead_port),
            format!("http://127.0.0.1:{}/d", dead_port),
            &adm2_sk,
            [10u8; 32],
            NominatedBy::Creator,
        );

        let req1 = SyncLockBatchRequest {
            anchor_id,
            bucket,
            recipient_nonce: nonce,
            entries: vec![req_entry_hex],
            manifest: None,
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: Vec::new(),
        };
        let req2 = req1.clone();

        let client = sync_client::create_sync_http_client();
        let empty_cache = std::collections::BTreeMap::new();
        let res = dispatch_lock_committee_batches(
            &client,
            &[(srv1, req1), (srv2, req2)],
            Duration::from_secs(2),
            &empty_cache,
        )
        .await;

        assert_eq!(res.receipts.len(), 1);
        assert_eq!(res.pending_retries.len(), 1);
        assert_eq!(res.transport_errors.len(), 1);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn k1_dispatch_rejects_forged_conflict_receipt_wrong_nonce_and_hash_mismatch() {
        use ed25519_dalek::Signer;
        use human_money_core::humoco_proto::causal::{LockEntry, HOP_ENCRYPTED_PAYLOAD_LEN};

        let sk = ed25519_dalek::SigningKey::from_bytes(&[17u8; 32]);
        let lock_pub = sk.verifying_key().to_bytes();
        let anchor_id = [1u8; 32];
        let bucket = [2u8; 32];
        let slot = [3u8; 32];
        let child_lock = [4u8; 32];
        let nonce = [6u8; 32];

        let fake_entry = LockEntry {
            slot,
            parent_slot: [0u8; 32],
            output_branch: 0,
            depth: 0,
            child_lock,
            sender_pubkey: [11u8; 32],
            receiver_pubkey_hash: [12u8; 32],
            change_pubkey_hash: None,
            causal_sig: [13u8; 64],
            root_mig_sig: Some([14u8; 64]),
            encrypted_payload: [0u8; HOP_ENCRYPTED_PAYLOAD_LEN],
            pow_nonce: 0,
        };
        let entry_hex = fake_entry.to_wire_hex().unwrap();
        let real_hash = fake_entry.entry_hash().unwrap();

        let make_conflict_receipt = |recipient_nonce: [u8; 32], entry_hash: [u8; 32]| {
            let mut r = LockReceipt {
                kind: LockReceiptKind::ConflictSeen,
                lock_pub,
                bucket,
                slot,
                child_lock,
                entry_hash,
                retain_until_quarter: 8159,
                manifest_revision: 1,
                write_seq: 1,
                bucket_head: [9u8; 32],
                recipient_nonce,
                sig: [0u8; 64],
            };
            r.sig = sk.sign(&r.digest()).to_bytes();
            r
        };

        // Case 1: valid signature + hash, WRONG recipient_nonce -> must ignore conflict & schedule retry
        // Case 2: valid signature + nonce, WRONG entry_hash -> must ignore conflict & schedule retry
        for bad_receipt in [
            make_conflict_receipt([0xFF; 32], real_hash),
            make_conflict_receipt(nonce, [0xEE; 32]),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let resp_body = serde_json::json!({
                "status": "conflict",
                "bucket": hex::encode(bucket),
                "retain_until_quarter": 8159,
                "receipts": [],
                "conflict": {
                    "entry_index": 0,
                    "slot": hex::encode(slot),
                    "receipt": bad_receipt,
                    "competing_entry": entry_hex,
                }
            })
            .to_string();

            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let req = read_http_request(&mut stream).await;
                assert!(req.starts_with(b"POST "));
                let http = format!(
                    "HTTP/1.1 409 Conflict\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http.as_bytes()).await.unwrap();
            });

            let adm_sk = SigningKey::from_bytes(&[8u8; 32]);
            let srv = crate::sync_client::signed_server_entry_for_test(
                format!("http://127.0.0.1:{}/sync.php", addr.port()),
                format!("http://127.0.0.1:{}/d", addr.port()),
                &adm_sk,
                lock_pub,
                NominatedBy::Creator,
            );
            let req = SyncLockBatchRequest {
                anchor_id,
                bucket,
                recipient_nonce: nonce,
                entries: vec![entry_hex.clone()],
                manifest: None,
                genesis_ticket: None,
                known_head_receipt: None,
                quorum_certificates: Vec::new(),
            };

            let client = sync_client::create_sync_http_client();
            let empty_cache = std::collections::BTreeMap::new();
            let res = dispatch_lock_committee_batches(
                &client,
                &[(srv, req)],
                Duration::from_secs(2),
                &empty_cache,
            )
            .await;
            assert!(
                res.competing_entries.is_empty(),
                "Forged/mismatched ConflictSeen receipt must NOT yield competing_entry"
            );
            assert!(
                res.receipts.is_empty(),
                "Rejected ConflictSeen receipt must not enter receipts"
            );
            assert_eq!(
                res.pending_retries.len(),
                1,
                "Rejected ConflictSeen must NOT satisfy had_server_receipt"
            );
            server.await.unwrap();
        }
    }

    #[test]
    fn test_s04_f4_sybil_fold_skips_candidates_without_registrable_domain() {
        let c_empty = SybilServerCandidate {
            write_url: String::new(),
            lock_pub: [1u8; 32],
            admin_pub: Some([11u8; 32]),
            asn: None,
        };
        let c_invalid = SybilServerCandidate {
            write_url: "not-a-valid-url".to_string(),
            lock_pub: [2u8; 32],
            admin_pub: Some([12u8; 32]),
            asn: None,
        };
        let c_valid = SybilServerCandidate {
            write_url: "https://honest.example/sync.php".to_string(),
            lock_pub: [3u8; 32],
            admin_pub: Some([13u8; 32]),
            asn: None,
        };
        let folded = sybil_fold_committee(&[c_empty, c_invalid, c_valid]);
        assert_eq!(
            folded.len(),
            1,
            "S04-F4: candidates without a registrable domain must be excluded"
        );
        assert_eq!(folded[0].lock_pub, [3u8; 32]);
    }

    #[tokio::test]
    async fn test_s04_f1_dispatch_rejects_unmatched_first_write_and_conflict_in_receipts_array() {
        use ed25519_dalek::Signer;
        use human_money_core::humoco_proto::causal::{LockEntry, HOP_ENCRYPTED_PAYLOAD_LEN};

        let sk = ed25519_dalek::SigningKey::from_bytes(&[27u8; 32]);
        let lock_pub = sk.verifying_key().to_bytes();
        let anchor_id = [1u8; 32];
        let bucket = [2u8; 32];
        let slot = [3u8; 32];
        let child_lock = [4u8; 32];
        let nonce = [6u8; 32];

        let req_entry = LockEntry {
            slot,
            parent_slot: [0u8; 32],
            output_branch: 0,
            depth: 0,
            child_lock,
            sender_pubkey: [11u8; 32],
            receiver_pubkey_hash: [12u8; 32],
            change_pubkey_hash: None,
            causal_sig: [13u8; 64],
            root_mig_sig: Some([14u8; 64]),
            encrypted_payload: [0u8; HOP_ENCRYPTED_PAYLOAD_LEN],
            pow_nonce: 0,
        };
        let req_entry_hex = req_entry.to_wire_hex().unwrap();
        let req_entry_hash = req_entry.entry_hash().unwrap();

        let sign = |mut r: LockReceipt| {
            r.sig = sk.sign(&r.digest()).to_bytes();
            r
        };

        // Case 1: ConflictSeen smuggled inside body.receipts (with conflict: null)
        let smuggled_conflict = sign(LockReceipt {
            kind: LockReceiptKind::ConflictSeen,
            lock_pub,
            bucket,
            slot,
            child_lock: [0xEE; 32],
            entry_hash: [0xDD; 32],
            retain_until_quarter: 8159,
            manifest_revision: 1,
            write_seq: 1,
            bucket_head: [9u8; 32],
            recipient_nonce: nonce,
            sig: [0u8; 64],
        });
        // Case 2: FirstWrite with wrong bucket
        let wrong_bucket_fw = sign(LockReceipt {
            kind: LockReceiptKind::FirstWrite,
            lock_pub,
            bucket: [0xFF; 32],
            slot,
            child_lock,
            entry_hash: req_entry_hash,
            retain_until_quarter: 8159,
            manifest_revision: 1,
            write_seq: 1,
            bucket_head: [9u8; 32],
            recipient_nonce: nonce,
            sig: [0u8; 64],
        });
        // Case 3: FirstWrite with wrong recipient_nonce
        let wrong_nonce_fw = sign(LockReceipt {
            kind: LockReceiptKind::FirstWrite,
            lock_pub,
            bucket,
            slot,
            child_lock,
            entry_hash: req_entry_hash,
            retain_until_quarter: 8159,
            manifest_revision: 1,
            write_seq: 1,
            bucket_head: [9u8; 32],
            recipient_nonce: [0xAA; 32],
            sig: [0u8; 64],
        });
        // Case 4: FirstWrite with wrong slot / child_lock
        let wrong_entry_fw = sign(LockReceipt {
            kind: LockReceiptKind::FirstWrite,
            lock_pub,
            bucket,
            slot: [0xBB; 32],
            child_lock,
            entry_hash: req_entry_hash,
            retain_until_quarter: 8159,
            manifest_revision: 1,
            write_seq: 1,
            bucket_head: [9u8; 32],
            recipient_nonce: nonce,
            sig: [0u8; 64],
        });

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let resp_body = serde_json::json!({
            "status": "ok",
            "bucket": hex::encode(bucket),
            "retain_until_quarter": 8159,
            "receipts": [smuggled_conflict, wrong_bucket_fw, wrong_nonce_fw, wrong_entry_fw],
            "conflict": null,
        })
        .to_string();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut stream).await;
            assert!(req.starts_with(b"POST "));
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(http.as_bytes()).await.unwrap();
        });

        let adm_sk = SigningKey::from_bytes(&[8u8; 32]);
        let srv = crate::sync_client::signed_server_entry_for_test(
            format!("http://127.0.0.1:{}/sync.php", addr.port()),
            format!("http://127.0.0.1:{}/d", addr.port()),
            &adm_sk,
            lock_pub,
            NominatedBy::Creator,
        );
        let req = SyncLockBatchRequest {
            anchor_id,
            bucket,
            recipient_nonce: nonce,
            entries: vec![req_entry_hex],
            manifest: None,
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: Vec::new(),
        };

        let client = sync_client::create_sync_http_client();
        let empty_cache = std::collections::BTreeMap::new();
        let res = dispatch_lock_committee_batches(
            &client,
            &[(srv, req)],
            Duration::from_secs(2),
            &empty_cache,
        )
        .await;
        assert!(
            res.receipts.is_empty(),
            "S04-F1: smuggled ConflictSeen & mismatched FirstWrite receipts must all be dropped, got {:?}",
            res.receipts
        );
        assert_eq!(
            res.pending_retries.len(),
            1,
            "S04-F1: unmatched receipts must NOT satisfy had_server_receipt"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_dispatch_lock_committee_batches_treats_410_retention_expired_without_revocation()
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = serde_json::json!({ "error": "retention_expired" }).to_string();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut stream).await;
            assert!(req.starts_with(b"POST "));
            let http = format!(
                "HTTP/1.1 410 Gone\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(http.as_bytes()).await.unwrap();
        });

        let adm_sk = SigningKey::from_bytes(&[19u8; 32]);
        let lock_sk = SigningKey::from_bytes(&[20u8; 32]);
        let srv = crate::sync_client::signed_server_entry_for_test(
            format!("http://127.0.0.1:{}/sync.php", addr.port()),
            format!("http://127.0.0.1:{}/d", addr.port()),
            &adm_sk,
            lock_sk.verifying_key().to_bytes(),
            NominatedBy::Creator,
        );
        let req = SyncLockBatchRequest {
            anchor_id: [0xABu8; 32],
            bucket: [0xCDu8; 32],
            recipient_nonce: [0xEFu8; 32],
            entries: vec![],
            manifest: None,
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: Vec::new(),
        };

        let client = sync_client::create_sync_http_client();
        let empty_cache = std::collections::BTreeMap::new();
        let res = dispatch_lock_committee_batches(
            &client,
            &[(srv.clone(), req)],
            Duration::from_secs(2),
            &empty_cache,
        )
        .await;

        assert!(res.had_retention_expired);
        assert!(res.revoked_notices.is_empty());
        assert!(res.pending_retries.is_empty());
        assert_eq!(res.http_statuses, vec![(srv.lock_pub, Some(410))]);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_retry_422_missing_parent_chunks_hop0_over_64_entries() {
        use ed25519_dalek::Signer;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let captured_batches =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let captured_ref = std::sync::Arc::clone(&captured_batches);

        let adm_sk = SigningKey::from_bytes(&[29u8; 32]);
        let lock_sk = SigningKey::from_bytes(&[30u8; 32]);
        let lock_pub = lock_sk.verifying_key().to_bytes();
        let srv = crate::sync_client::signed_server_entry_for_test(
            format!("http://127.0.0.1:{}/sync.php", addr.port()),
            format!("http://127.0.0.1:{}/d", addr.port()),
            &adm_sk,
            lock_pub,
            NominatedBy::Creator,
        );
        let anchor_id = [0xABu8; 32];
        let bucket = human_money_core::humoco_proto::derive_bucket(&anchor_id, &lock_pub);
        let retain_q = human_money_core::humoco_proto::encode_quarter(2035, 4).unwrap();

        let srv_sk = lock_sk.clone();
        let server = tokio::spawn(async move {
            for wave_idx in 0..2 {
                let Ok(Ok((mut stream, _))) =
                    tokio::time::timeout(Duration::from_secs(1), listener.accept()).await
                else {
                    break;
                };
                let raw = read_http_request(&mut stream).await;
                let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                let val: serde_json::Value = serde_json::from_slice(&raw[sep + 4..]).unwrap();
                let req: SyncLockBatchRequest = serde_json::from_value(val.clone()).unwrap();
                let count = req.entries.len();
                captured_ref.lock().unwrap().push(val);

                let receipts: Vec<LockReceipt> = req
                    .entries
                    .iter()
                    .enumerate()
                    .map(|(i, hex_str)| {
                        let wire = human_money_core::humoco_proto::decode_hex_fixed::<
                            { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                        >(hex_str)
                        .unwrap();
                        let entry =
                            human_money_core::humoco_proto::causal::LockEntry::from_wire_bytes(
                                &wire,
                            )
                            .unwrap();
                        let mut r = LockReceipt {
                            kind: LockReceiptKind::FirstWrite,
                            lock_pub,
                            bucket,
                            slot: entry.slot,
                            child_lock: entry.child_lock,
                            entry_hash: entry.entry_hash().unwrap(),
                            retain_until_quarter: retain_q,
                            manifest_revision: 1,
                            write_seq: (wave_idx as u64) * 64 + (i as u64) + 1,
                            bucket_head: [0x33u8; 32],
                            recipient_nonce: req.recipient_nonce,
                            sig: [0u8; 64],
                        };
                        r.sig = srv_sk.sign(&r.digest()).to_bytes();
                        r
                    })
                    .collect();

                let resp = serde_json::json!({
                    "status": "ok",
                    "bucket": hex::encode(bucket),
                    "retain_until_quarter": retain_q,
                    "receipts": receipts,
                    "conflict": serde_json::Value::Null,
                    "wave_idx": wave_idx,
                    "seen": count,
                })
                .to_string();
                let http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    resp.len(),
                    resp
                );
                stream.write_all(http.as_bytes()).await.unwrap();
            }
        });

        let signer_sk = SigningKey::from_bytes(&[31u8; 32]);
        let mk_entry = |depth: u32, idx: u8| -> String {
            let mut e = LockEntry {
                slot: [idx; 32],
                parent_slot: if depth == 0 { [0u8; 32] } else { [idx; 32] },
                output_branch: 0,
                depth,
                child_lock: [idx; 32],
                sender_pubkey: signer_sk.verifying_key().to_bytes(),
                receiver_pubkey_hash: [0x11; 32],
                change_pubkey_hash: None,
                causal_sig: [0; 64],
                root_mig_sig: if depth == 0 { Some([0; 64]) } else { None },
                encrypted_payload: [0x55; 361],
                pow_nonce: 0,
            };
            e.causal_sig = [idx; 64];
            e.to_wire_hex().unwrap()
        };

        // Trigger request starts at depth > 0
        let delta_req = SyncLockBatchRequest {
            anchor_id,
            bucket,
            recipient_nonce: [0xEEu8; 32],
            entries: vec![mk_entry(65, 65)],
            manifest: None,
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: Vec::new(),
        };
        let hop0_all: Vec<String> = (0u8..66).map(|i| mk_entry(u32::from(i), i)).collect();

        let mut dispatch = CommitteeDispatchResult {
            rejected_errors: vec![(
                srv.lock_pub,
                422,
                human_money_core::humoco_proto::LOCK_ERR_MISSING_PARENT.to_string(),
            )],
            ..Default::default()
        };

        let client = sync_client::create_sync_http_client();
        let empty_cache = std::collections::BTreeMap::new();
        retry_422_missing_parent_from_hop0(
            &client,
            Duration::from_secs(2),
            &empty_cache,
            &[(srv.clone(), delta_req)],
            &mut dispatch,
            || Some((hop0_all, Vec::new())),
        )
        .await;

        server.await.unwrap();
        assert!(
            dispatch.rejected_errors.is_empty(),
            "canonical missing_parent 422 must be cleared after successful hop-0 catch-up"
        );
        let batches = captured_batches.lock().unwrap();
        assert_eq!(
            batches.len(),
            2,
            "66 entries MUST chunk into 2 waves (64 + 2)"
        );
        assert_eq!(batches[0]["entries"].as_array().unwrap().len(), 64);
        assert_eq!(batches[1]["entries"].as_array().unwrap().len(), 2);
        assert_eq!(dispatch.receipts.len(), 66);
        assert!(dispatch.pending_retries.is_empty());
    }

    #[tokio::test]
    async fn plan04_wave_chunks_dispatch_sequentially_and_preserve_unretried_pending_retries() {
        use ed25519_dalek::Signer;
        use human_money_core::humoco_proto::causal::LockEntry;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let sk1 = SigningKey::from_bytes(&[41u8; 32]);
        let sk2 = SigningKey::from_bytes(&[42u8; 32]);
        let lp1 = sk1.verifying_key().to_bytes();
        let lp2 = sk2.verifying_key().to_bytes();
        let anchor_id = [0x11u8; 32];
        let bucket = human_money_core::humoco_proto::derive_bucket(&anchor_id, &lp1);
        let retain_q = human_money_core::humoco_proto::encode_quarter(2035, 4).unwrap();
        let nonce = [0x22u8; 32];

        let seen_slots = std::sync::Arc::new(std::sync::Mutex::new(Vec::<[u8; 32]>::new()));
        let seen_ref = std::sync::Arc::clone(&seen_slots);
        let sk_srv = sk1.clone();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let raw = read_http_request(&mut stream).await;
                let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                let req: SyncLockBatchRequest = serde_json::from_slice(&raw[sep + 4..]).unwrap();
                let wire = human_money_core::humoco_proto::decode_hex_fixed::<
                    { human_money_core::humoco_proto::causal::LOCK_ENTRY_WIRE_LEN },
                >(&req.entries[0])
                .unwrap();
                let entry = LockEntry::from_wire_bytes(&wire).unwrap();
                seen_ref.lock().unwrap().push(entry.slot);
                let mut r = LockReceipt {
                    kind: LockReceiptKind::FirstWrite,
                    lock_pub: lp1,
                    bucket,
                    slot: entry.slot,
                    child_lock: entry.child_lock,
                    entry_hash: entry.entry_hash().unwrap(),
                    retain_until_quarter: retain_q,
                    manifest_revision: 1,
                    write_seq: 1,
                    bucket_head: [0x33u8; 32],
                    recipient_nonce: nonce,
                    sig: [0u8; 64],
                };
                r.sig = sk_srv.sign(&r.digest()).to_bytes();
                let body = serde_json::to_string(&serde_json::json!({
                    "status": "ok",
                    "bucket": hex::encode(bucket),
                    "retain_until_quarter": retain_q,
                    "receipts": [r],
                    "conflict": serde_json::Value::Null,
                }))
                .unwrap();
                let http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http.as_bytes()).await.unwrap();
            }
        });

        let adm_sk = SigningKey::from_bytes(&[43u8; 32]);
        let srv1 = crate::sync_client::signed_server_entry_for_test(
            format!("http://127.0.0.1:{}/sync.php", addr.port()),
            format!("http://127.0.0.1:{}/d", addr.port()),
            &adm_sk,
            lp1,
            NominatedBy::Creator,
        );
        let srv2 = crate::sync_client::signed_server_entry_for_test(
            "http://127.0.0.1:9/sync.php",
            "http://127.0.0.1:9/d",
            &adm_sk,
            lp2,
            NominatedBy::Creator,
        );
        let mk_req = |slot_fill: u8| {
            let e = LockEntry {
                slot: [slot_fill; 32],
                parent_slot: if slot_fill == 1 { [0u8; 32] } else { [1u8; 32] },
                output_branch: 0,
                depth: if slot_fill == 1 { 0 } else { 1 },
                child_lock: [slot_fill; 32],
                sender_pubkey: [0x55u8; 32],
                receiver_pubkey_hash: [0x66u8; 32],
                change_pubkey_hash: None,
                causal_sig: [0u8; 64],
                root_mig_sig: if slot_fill == 1 {
                    Some([0u8; 64])
                } else {
                    None
                },
                encrypted_payload: [0x77u8; 361],
                pow_nonce: 0,
            };
            SyncLockBatchRequest {
                anchor_id,
                bucket,
                recipient_nonce: nonce,
                entries: vec![e.to_wire_hex().unwrap()],
                manifest: None,
                genesis_ticket: None,
                known_head_receipt: None,
                quorum_certificates: Vec::new(),
            }
        };

        let waves = vec![
            vec![(srv1.clone(), mk_req(1))],
            vec![(srv1.clone(), mk_req(2))],
        ];
        let client = sync_client::create_sync_http_client();
        let empty_cache = std::collections::BTreeMap::new();
        let mut res = dispatch_lock_committee_wave_chunks(
            &client,
            &waves,
            Duration::from_secs(2),
            &empty_cache,
        )
        .await;
        server.await.unwrap();
        assert_eq!(*seen_slots.lock().unwrap(), vec![[1u8; 32], [2u8; 32]]);
        assert_eq!(res.receipts.len(), 2);

        // Verify replace_retried_pending_retries preserves unretried srv2 while clearing retried srv1.
        res.pending_retries.push((srv1.clone(), mk_req(1)));
        res.pending_retries.push((srv2.clone(), mk_req(1)));
        let retried: HashSet<LockPubKey> = HashSet::from([srv1.lock_pub]);
        replace_retried_pending_retries(&mut res, &retried, Vec::new());
        assert_eq!(res.pending_retries.len(), 1);
        assert_eq!(res.pending_retries[0].0.lock_pub, srv2.lock_pub);
    }

    #[test]
    fn update_active_locks_after_wave_evicts_only_conflict_signer_and_keeps_honest_servers_on_410()
    {
        use ed25519_dalek::Signer;
        let sk_honest = SigningKey::from_bytes(&[51u8; 32]);
        let sk_conflict = SigningKey::from_bytes(&[52u8; 32]);
        let sk_pending = SigningKey::from_bytes(&[53u8; 32]);
        let lp_honest = sk_honest.verifying_key().to_bytes();
        let lp_conflict = sk_conflict.verifying_key().to_bytes();
        let lp_pending = sk_pending.verifying_key().to_bytes();

        let slot = [0x99u8; 32];
        let child_lock = [0x88u8; 32];
        let retain_q = human_money_core::humoco_proto::encode_quarter(2035, 4).unwrap();
        let competing = human_money_core::humoco_proto::causal::LockEntry {
            slot,
            parent_slot: [0u8; 32],
            output_branch: 0,
            depth: 0,
            child_lock,
            sender_pubkey: [0x11u8; 32],
            receiver_pubkey_hash: [0x22u8; 32],
            change_pubkey_hash: None,
            causal_sig: [0u8; 64],
            root_mig_sig: Some([0u8; 64]),
            encrypted_payload: [0x33u8; 361],
            pow_nonce: 0,
        };
        let mk_receipt = |sk: &SigningKey, kind: LockReceiptKind| {
            let mut r = LockReceipt {
                kind,
                lock_pub: sk.verifying_key().to_bytes(),
                bucket: [0x10u8; 32],
                slot,
                child_lock,
                entry_hash: competing.entry_hash().unwrap(),
                retain_until_quarter: retain_q,
                manifest_revision: 1,
                write_seq: 1,
                bucket_head: [0x44u8; 32],
                recipient_nonce: [0x55u8; 32],
                sig: [0u8; 64],
            };
            r.sig = sk.sign(&r.digest()).to_bytes();
            r
        };

        let pending_srv = crate::sync_client::signed_server_entry_for_test(
            "http://127.0.0.1:9/sync.php",
            "http://127.0.0.1:9/d",
            &sk_pending,
            lp_pending,
            NominatedBy::Creator,
        );
        let dummy_req = SyncLockBatchRequest {
            anchor_id: [0x77u8; 32],
            bucket: [0x10u8; 32],
            recipient_nonce: [0x55u8; 32],
            entries: vec![],
            manifest: None,
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: vec![],
        };

        // FirstWrite receipt appears BEFORE ConflictSeen for the same slot, plus 410 retention_expired.
        let step_res = CommitteeDispatchResult {
            receipts: vec![
                mk_receipt(&sk_honest, LockReceiptKind::FirstWrite),
                mk_receipt(&sk_conflict, LockReceiptKind::ConflictSeen),
            ],
            competing_entries: vec![competing],
            pending_retries: vec![(pending_srv, dummy_req)],
            had_retention_expired: true,
            had_epoch_frozen: false,
            ..Default::default()
        };

        let mut active_locks = HashSet::from([lp_honest, lp_conflict, lp_pending]);
        update_active_locks_after_wave(&mut active_locks, &step_res);

        assert!(
            active_locks.contains(&lp_honest),
            "honest FirstWrite server must stay active despite another server returning ConflictSeen and 410"
        );
        assert!(
            !active_locks.contains(&lp_conflict),
            "server that returned ConflictSeen must be evicted from subsequent waves"
        );
        assert!(
            !active_locks.contains(&lp_pending),
            "server with incomplete pending_retries must be evicted from subsequent waves"
        );

        let frozen_res = CommitteeDispatchResult {
            had_epoch_frozen: true,
            ..Default::default()
        };
        update_active_locks_after_wave(&mut active_locks, &frozen_res);
        assert!(
            active_locks.is_empty(),
            "had_epoch_frozen must clear remaining active_locks"
        );
    }

    fn build_test_manifest_and_srv(
        port: u16,
        seed: u8,
        revision: u64,
        retain_q: u16,
    ) -> (
        ServerEntry,
        SigningKey,
        human_money_core::humoco_proto::manifest::AnchorManifest,
        [u8; 32],
        [u8; 32],
    ) {
        use human_money_core::humoco_proto::manifest::{AnchorAuthority, AnchorManifest};
        let adm_sk = SigningKey::from_bytes(&[seed; 32]);
        let lock_sk = SigningKey::from_bytes(&[seed + 1; 32]);
        let creator_mig_sk = SigningKey::from_bytes(&[seed + 2; 32]);
        let lock_pub = lock_sk.verifying_key().to_bytes();
        let srv = crate::sync_client::signed_server_entry_for_test(
            format!("http://127.0.0.1:{port}/sync.php"),
            format!("http://127.0.0.1:{port}/d"),
            &adm_sk,
            lock_pub,
            NominatedBy::Creator,
        );
        let mut manifest = AnchorManifest {
            revision: 1,
            threshold: 1,
            servers: vec![srv.clone()],
            successors: vec![],
            authority: AnchorAuthority {
                creator_mig_pub: creator_mig_sk.verifying_key().to_bytes(),
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let anchor_id = manifest.rev1_anchor_id().unwrap();
        manifest.revision = revision;
        let bucket = human_money_core::humoco_proto::derive_bucket(&anchor_id, &lock_pub);
        (srv, lock_sk, manifest, anchor_id, bucket)
    }

    fn make_test_lock_entry(
        slot_fill: u8,
        depth: u32,
    ) -> human_money_core::humoco_proto::causal::LockEntry {
        human_money_core::humoco_proto::causal::LockEntry {
            slot: [slot_fill; 32],
            parent_slot: if depth == 0 {
                [0u8; 32]
            } else {
                [slot_fill - 1; 32]
            },
            output_branch: 0,
            depth,
            child_lock: [slot_fill; 32],
            sender_pubkey: [0x55u8; 32],
            receiver_pubkey_hash: [0x66u8; 32],
            change_pubkey_hash: None,
            causal_sig: [0u8; 64],
            root_mig_sig: if depth == 0 { Some([0u8; 64]) } else { None },
            encrypted_payload: [0x77u8; 361],
            pow_nonce: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sign_test_receipt(
        lock_sk: &SigningKey,
        kind: LockReceiptKind,
        bucket: [u8; 32],
        slot: [u8; 32],
        child_lock: [u8; 32],
        entry_hash: [u8; 32],
        retain_until_quarter: u16,
        manifest_revision: u64,
        write_seq: u64,
        recipient_nonce: [u8; 32],
    ) -> LockReceipt {
        use ed25519_dalek::Signer;
        let mut r = LockReceipt {
            kind,
            lock_pub: lock_sk.verifying_key().to_bytes(),
            bucket,
            slot,
            child_lock,
            entry_hash,
            retain_until_quarter,
            manifest_revision,
            write_seq,
            bucket_head: [0x11u8; 32],
            recipient_nonce,
            sig: [0u8; 64],
        };
        r.sig = lock_sk.sign(&r.digest()).to_bytes();
        r
    }

    fn format_ok_receipts_http(
        bucket: [u8; 32],
        retain_q: u16,
        receipts: Vec<LockReceipt>,
    ) -> String {
        let body = serde_json::json!({
            "status": "ok",
            "bucket": hex::encode(bucket),
            "retain_until_quarter": retain_q,
            "receipts": receipts,
            "conflict": serde_json::Value::Null,
        })
        .to_string();
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        )
    }

    #[tokio::test]
    async fn test_dispatch_wave_chunks_handles_plan03_healed_ancestor_conflict_seen_without_evicting_wave2(
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let retain_q = human_money_core::humoco_proto::encode_quarter(2035, 4).unwrap();
        let (srv, lock_sk, manifest, anchor_id, bucket) =
            build_test_manifest_and_srv(addr.port(), 61, 1, retain_q);
        let nonce = [0x44u8; 32];
        let (e0, e1, e2) = (
            make_test_lock_entry(1, 0),
            make_test_lock_entry(2, 1),
            make_test_lock_entry(3, 2),
        );

        let wave_requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<[u8; 32]>>::new()));
        let wave_ref = std::sync::Arc::clone(&wave_requests);
        let (e0_c, e1_c, e2_c) = (e0.clone(), e1.clone(), e2.clone());
        let server = tokio::spawn(async move {
            for wave_idx in 0..2 {
                let Ok(Ok((mut stream, _))) =
                    tokio::time::timeout(Duration::from_secs(1), listener.accept()).await
                else {
                    break;
                };
                let raw = read_http_request(&mut stream).await;
                let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                let req: SyncLockBatchRequest = serde_json::from_slice(&raw[sep + 4..]).unwrap();
                wave_ref.lock().unwrap().push(
                    req.entries
                        .iter()
                        .filter_map(|h| entry_slot_from_wire_hex(h))
                        .collect(),
                );
                let receipts = if wave_idx == 0 {
                    vec![
                        sign_test_receipt(
                            &lock_sk,
                            LockReceiptKind::ConflictSeen,
                            bucket,
                            e0_c.slot,
                            [0xEE; 32],
                            [0xEF; 32],
                            retain_q,
                            1,
                            1,
                            nonce,
                        ),
                        sign_test_receipt(
                            &lock_sk,
                            LockReceiptKind::FirstWrite,
                            bucket,
                            e1_c.slot,
                            e1_c.child_lock,
                            e1_c.entry_hash().unwrap(),
                            retain_q,
                            1,
                            2,
                            nonce,
                        ),
                    ]
                } else {
                    vec![sign_test_receipt(
                        &lock_sk,
                        LockReceiptKind::FirstWrite,
                        bucket,
                        e2_c.slot,
                        e2_c.child_lock,
                        e2_c.entry_hash().unwrap(),
                        retain_q,
                        1,
                        3,
                        nonce,
                    )]
                };
                stream
                    .write_all(format_ok_receipts_http(bucket, retain_q, receipts).as_bytes())
                    .await
                    .unwrap();
            }
        });

        let mk_req = |entries: Vec<String>| SyncLockBatchRequest {
            anchor_id,
            bucket,
            recipient_nonce: nonce,
            entries,
            manifest: Some(manifest.clone()),
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: Vec::new(),
        };
        let empty_cache = std::collections::BTreeMap::new();
        let res = dispatch_lock_committee_wave_chunks(
            &sync_client::create_sync_http_client(),
            &[
                vec![(
                    srv.clone(),
                    mk_req(vec![e0.to_wire_hex().unwrap(), e1.to_wire_hex().unwrap()]),
                )],
                vec![(srv, mk_req(vec![e2.to_wire_hex().unwrap()]))],
            ],
            Duration::from_secs(2),
            &empty_cache,
        )
        .await;
        server.await.unwrap();

        assert_eq!(
            wave_requests.lock().unwrap().len(),
            2,
            "Wave 2 must be dispatched"
        );
        assert!(res.pending_retries.is_empty());
        assert_eq!(res.receipts.len(), 2);
        assert!(res
            .receipts
            .iter()
            .all(|r| matches!(r.kind, LockReceiptKind::FirstWrite)));
        assert_eq!(
            [res.receipts[0].slot, res.receipts[1].slot],
            [e1.slot, e2.slot]
        );
    }

    async fn run_unexcused_conflict_case(
        with_manifest: bool,
        receipts_fn: impl FnOnce(
            &SigningKey,
            [u8; 32],
            u16,
            [u8; 32],
            &human_money_core::humoco_proto::causal::LockEntry,
            &human_money_core::humoco_proto::causal::LockEntry,
        ) -> Vec<LockReceipt>,
    ) -> CommitteeDispatchResult {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let retain_q = human_money_core::humoco_proto::encode_quarter(2035, 4).unwrap();
        let (srv, lock_sk, manifest, anchor_id, bucket) =
            build_test_manifest_and_srv(addr.port(), 63, 2, retain_q);
        let nonce = [0x45u8; 32];
        let (e0, e1) = (make_test_lock_entry(10, 0), make_test_lock_entry(11, 1));
        let receipts = receipts_fn(&lock_sk, bucket, retain_q, nonce, &e0, &e1);
        let http = format_ok_receipts_http(bucket, retain_q, receipts);
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let raw = read_http_request(&mut stream).await;
            assert!(raw.starts_with(b"POST "));
            stream.write_all(http.as_bytes()).await.unwrap();
        });
        let req = SyncLockBatchRequest {
            anchor_id,
            bucket,
            recipient_nonce: nonce,
            entries: vec![e0.to_wire_hex().unwrap(), e1.to_wire_hex().unwrap()],
            manifest: with_manifest.then_some(manifest),
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: Vec::new(),
        };
        let empty_cache = std::collections::BTreeMap::new();
        let res = dispatch_lock_committee_batches(
            &sync_client::create_sync_http_client(),
            &[(srv, req)],
            Duration::from_secs(2),
            &empty_cache,
        )
        .await;
        server.await.unwrap();
        res
    }

    #[tokio::test]
    async fn test_dispatch_batches_does_not_cover_ancestor_conflict_without_matching_final_first_write(
    ) {
        let other_q = human_money_core::humoco_proto::encode_quarter(2036, 1).unwrap();
        // (a) Ancestor ConflictSeen without final FirstWrite
        let res_a = run_unexcused_conflict_case(true, |sk, b, rq, n, e0, _e1| {
            vec![sign_test_receipt(
                sk,
                LockReceiptKind::ConflictSeen,
                b,
                e0.slot,
                [0xAA; 32],
                [0xBB; 32],
                rq,
                2,
                1,
                n,
            )]
        })
        .await;
        assert_eq!(res_a.pending_retries.len(), 1);
        assert!(res_a
            .receipts
            .iter()
            .all(|r| !matches!(r.kind, LockReceiptKind::ConflictSeen)));

        // (b) Wave > 0 (`manifest: None`): ancestor ConflictSeen with mismatched revision/retention vs final FirstWrite
        let res_b = run_unexcused_conflict_case(false, |sk, b, rq, n, e0, e1| {
            vec![
                sign_test_receipt(
                    sk,
                    LockReceiptKind::ConflictSeen,
                    b,
                    e0.slot,
                    [0xAA; 32],
                    [0xBB; 32],
                    other_q,
                    1,
                    1,
                    n,
                ),
                sign_test_receipt(
                    sk,
                    LockReceiptKind::FirstWrite,
                    b,
                    e1.slot,
                    e1.child_lock,
                    e1.entry_hash().unwrap(),
                    rq,
                    2,
                    2,
                    n,
                ),
            ]
        })
        .await;
        assert_eq!(res_b.pending_retries.len(), 1);
        assert!(res_b
            .receipts
            .iter()
            .all(|r| !matches!(r.kind, LockReceiptKind::ConflictSeen)));

        // (c) Final-slot ConflictSeen inside body.receipts
        let res_c = run_unexcused_conflict_case(true, |sk, b, rq, n, e0, e1| {
            vec![
                sign_test_receipt(
                    sk,
                    LockReceiptKind::FirstWrite,
                    b,
                    e0.slot,
                    e0.child_lock,
                    e0.entry_hash().unwrap(),
                    rq,
                    2,
                    1,
                    n,
                ),
                sign_test_receipt(
                    sk,
                    LockReceiptKind::ConflictSeen,
                    b,
                    e1.slot,
                    [0xAA; 32],
                    [0xBB; 32],
                    rq,
                    2,
                    2,
                    n,
                ),
            ]
        })
        .await;
        assert_eq!(res_c.pending_retries.len(), 1);
        assert!(res_c
            .receipts
            .iter()
            .all(|r| !matches!(r.kind, LockReceiptKind::ConflictSeen)));
    }

    #[tokio::test]
    async fn test_retry_422_missing_parent_from_hop0_filters_stale_revision_qcs() {
        use human_money_core::humoco_proto::types::QuorumCertificate;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let retain_q = human_money_core::humoco_proto::encode_quarter(2035, 4).unwrap();
        let (srv, lock_sk, manifest, anchor_id, bucket) =
            build_test_manifest_and_srv(addr.port(), 65, 2, retain_q);
        let nonce = [0x46u8; 32];
        let (e0, e1) = (make_test_lock_entry(1, 0), make_test_lock_entry(2, 1));
        let lock_pub = lock_sk.verifying_key().to_bytes();

        let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<u64>>::new()));
        let captured_ref = std::sync::Arc::clone(&captured);
        let (e0_c, e1_c, srv_sk) = (e0.clone(), e1.clone(), lock_sk.clone());
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let raw = read_http_request(&mut stream).await;
            let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let req: SyncLockBatchRequest = serde_json::from_slice(&raw[sep + 4..]).unwrap();
            captured_ref.lock().unwrap().push(
                req.quorum_certificates
                    .iter()
                    .filter_map(|q| q.manifest_revision().ok())
                    .collect(),
            );
            let receipts = vec![
                sign_test_receipt(
                    &srv_sk,
                    LockReceiptKind::FirstWrite,
                    bucket,
                    e0_c.slot,
                    e0_c.child_lock,
                    e0_c.entry_hash().unwrap(),
                    retain_q,
                    2,
                    1,
                    nonce,
                ),
                sign_test_receipt(
                    &srv_sk,
                    LockReceiptKind::FirstWrite,
                    bucket,
                    e1_c.slot,
                    e1_c.child_lock,
                    e1_c.entry_hash().unwrap(),
                    retain_q,
                    2,
                    2,
                    nonce,
                ),
            ];
            stream
                .write_all(format_ok_receipts_http(bucket, retain_q, receipts).as_bytes())
                .await
                .unwrap();
        });

        let mk_qc = |rev: u64| QuorumCertificate {
            slot: e0.slot,
            child_lock: e0.child_lock,
            receipts: vec![sign_test_receipt(
                &lock_sk,
                LockReceiptKind::FirstWrite,
                bucket,
                e0.slot,
                e0.child_lock,
                e0.entry_hash().unwrap(),
                retain_q,
                rev,
                1,
                nonce,
            )],
        };
        let delta_req = SyncLockBatchRequest {
            anchor_id,
            bucket,
            recipient_nonce: nonce,
            entries: vec![e1.to_wire_hex().unwrap()],
            manifest: Some(manifest),
            genesis_ticket: None,
            known_head_receipt: None,
            quorum_certificates: Vec::new(),
        };
        let mut dispatch = CommitteeDispatchResult {
            rejected_errors: vec![(
                lock_pub,
                422,
                human_money_core::humoco_proto::LOCK_ERR_MISSING_PARENT.to_string(),
            )],
            ..Default::default()
        };
        let empty_cache = std::collections::BTreeMap::new();
        retry_422_missing_parent_from_hop0(
            &sync_client::create_sync_http_client(),
            Duration::from_secs(2),
            &empty_cache,
            &[(srv, delta_req)],
            &mut dispatch,
            || {
                Some((
                    vec![e0.to_wire_hex().unwrap(), e1.to_wire_hex().unwrap()],
                    vec![mk_qc(1), mk_qc(2)],
                ))
            },
        )
        .await;
        server.await.unwrap();
        assert_eq!(captured.lock().unwrap()[0], vec![2]);
    }
}
