use super::offenders::resolve_current_did;
use super::*;
use std::collections::{BTreeMap, HashSet};

use human_money_core::humoco_proto::{
    decode_hex_fixed, types::LockPubKey, AnchorManifest, ServerEntry,
};
use humoco_market::CardStore;

use crate::models::{FrontendAddressBook, FrontendError};
use crate::services::common::{
    normalize_sync_url, resolve_server_locator, upsert_verified_lock_probe,
};
use crate::settings::{is_lock_admin_trusted, SecurityPolicy};
use crate::state::{
    load_store_opt, load_store_or_default, AppState, STORE_ADDRESS_BOOK, STORE_MARKET_CARDS,
};
use crate::sync_client::{self, FrontendLockServerProbeResult, SyncRevocationNotice};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerProbeOutcome {
    Healthy,
    Unhealthy,
    Revoked,
}

/// Pure decision helper classifying a server's `/info` response into healthy, unhealthy, or revoked
/// strictly against the expected manifest operator/lock identity (`admin_pub` and `lock_pub`).
pub(crate) fn classify_server_probe_info(
    info: &sync_client::SyncServerInfo,
    expected_lock_hex: &str,
    expected_admin_hex: &str,
    expected_write_url: &str,
    now_secs: u64,
) -> ServerProbeOutcome {
    let revoked = info.revocation.as_ref().is_some_and(|rev| {
        sync_client::verify_revocation_notice(rev, expected_admin_hex, expected_write_url).is_ok()
            && rev.effective_at <= now_secs
    });
    if revoked {
        return ServerProbeOutcome::Revoked;
    }
    let healthy = info.lock.as_ref().is_some_and(|l| {
        l.lock_pub.trim().eq_ignore_ascii_case(expected_lock_hex)
            && l.delegation.as_ref().is_some_and(|d| {
                sync_client::verify_lock_delegation(expected_lock_hex, d, Some(expected_admin_hex))
            })
    });
    if healthy {
        ServerProbeOutcome::Healthy
    } else {
        ServerProbeOutcome::Unhealthy
    }
}

/// Validates a signed same-`lock_pub` relocation notice and replacement probe, updating `probe_cache`
/// without revoking `expected_srv.lock_pub`, and returning the normalized verified probe on update.
pub(crate) fn try_apply_relocation_from_notice(
    probe_cache: &mut BTreeMap<String, FrontendLockServerProbeResult>,
    expected_srv: &ServerEntry,
    notice: &SyncRevocationNotice,
    replacement_probe: FrontendLockServerProbeResult,
) -> Option<FrontendLockServerProbeResult> {
    let admin_hex = hex::encode(expected_srv.admin_pub);
    let lock_hex = hex::encode(expected_srv.lock_pub);
    if sync_client::verify_revocation_notice(notice, &admin_hex, &expected_srv.write_url).is_err() {
        return None;
    }
    let rep = notice.replacement.as_ref()?;
    if !rep.drop_pub.trim().eq_ignore_ascii_case(&admin_hex)
        || sync_client::validate_sync_url(rep.write_url.trim()).is_err()
        || sync_client::validate_sync_read_url(rep.read_url.trim()).is_err()
    {
        return None;
    }
    if !replacement_probe.delegation_valid || !replacement_probe.passed {
        return None;
    }
    if !replacement_probe
        .lock_pub
        .trim()
        .eq_ignore_ascii_case(&lock_hex)
        || !replacement_probe
            .admin_pub
            .trim()
            .eq_ignore_ascii_case(&admin_hex)
    {
        return None;
    }
    let rep_w = normalize_sync_url(&rep.write_url);
    let rep_r = normalize_sync_url(&rep.read_url);
    let (cur_w, cur_r) = resolve_server_locator(expected_srv, probe_cache);
    if rep_w.is_empty()
        || rep_r.is_empty()
        || (rep_w == normalize_sync_url(&cur_w) && rep_r == normalize_sync_url(&cur_r))
        || normalize_sync_url(&replacement_probe.write_url) != rep_w
        || normalize_sync_url(&replacement_probe.read_url) != rep_r
    {
        return None;
    }
    if !replacement_probe.delegation.as_ref().is_some_and(|d| {
        normalize_sync_url(&d.write_url) == rep_w
            && normalize_sync_url(&d.read_url) == rep_r
            && crate::services::common::is_valid_delegation_for_entry(expected_srv, d)
    }) {
        return None;
    }
    upsert_verified_lock_probe(probe_cache, replacement_probe);
    probe_cache
        .get(&lock_hex)
        .filter(|c| {
            c.passed
                && c.delegation_valid
                && normalize_sync_url(&c.write_url) == rep_w
                && normalize_sync_url(&c.read_url) == rep_r
        })
        .cloned()
}

pub(crate) async fn try_follow_relocation_notice(
    client: &reqwest::Client,
    probe_cache: &mut BTreeMap<String, FrontendLockServerProbeResult>,
    expected_srv: &ServerEntry,
    notice: &SyncRevocationNotice,
) -> Option<FrontendLockServerProbeResult> {
    let admin_hex = hex::encode(expected_srv.admin_pub);
    let lock_hex = hex::encode(expected_srv.lock_pub);
    if sync_client::verify_revocation_notice(notice, &admin_hex, &expected_srv.write_url).is_err() {
        return None;
    }
    let rep = notice.replacement.as_ref()?;
    if !rep.drop_pub.trim().eq_ignore_ascii_case(&admin_hex)
        || sync_client::validate_sync_url(rep.write_url.trim()).is_err()
        || sync_client::validate_sync_read_url(rep.read_url.trim()).is_err()
    {
        return None;
    }
    let rep_w = normalize_sync_url(&rep.write_url);
    let rep_r = normalize_sync_url(&rep.read_url);
    let (cur_w, cur_r) = resolve_server_locator(expected_srv, probe_cache);
    if rep_w == normalize_sync_url(&cur_w) && rep_r == normalize_sync_url(&cur_r) {
        return None;
    }
    if let Some(cached) = probe_cache.get(&lock_hex) {
        if cached.passed
            && cached.delegation_valid
            && normalize_sync_url(&cached.write_url) == rep_w
            && normalize_sync_url(&cached.read_url) == rep_r
        {
            return Some(cached.clone());
        }
    }
    let Ok(rep_probe) = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        sync_client::probe_lock_server(client, &rep.write_url, Some(&admin_hex)),
    )
    .await
    else {
        return None;
    };
    try_apply_relocation_from_notice(probe_cache, expected_srv, notice, rep_probe)
}

/// Pure decision helper applying verified effective `SyncRevocationNotice` entries to anchor health,
/// skipping servers whose `lock_pub` relocated cleanly via a verified replacement probe.
pub(crate) fn apply_revocation_notices_to_health(
    health: &mut StoredAnchorHealth,
    notices: &[(LockPubKey, SyncRevocationNotice)],
    expected_servers: &[ServerEntry],
    relocated_lock_pubs: &HashSet<LockPubKey>,
    now_secs: u64,
) {
    for (lock_pub, notice) in notices {
        let lock_hex = hex::encode(lock_pub);
        if relocated_lock_pubs.contains(lock_pub) {
            health.unhealthy_since_by_lock_pub.remove(&lock_hex);
            continue;
        }
        let Some(srv) = expected_servers.iter().find(|s| s.lock_pub == *lock_pub) else {
            continue;
        };
        let expected_admin = hex::encode(srv.admin_pub);
        if sync_client::verify_revocation_notice(notice, &expected_admin, &srv.write_url).is_ok()
            && notice.effective_at <= now_secs
        {
            health.revoked_lock_pubs.insert(lock_hex);
        }
    }
}

/// Pure 5-day hysteresis and immediate-revocation state machine for server health demotions.
///
/// Clears servers that recovered in the current tick, preserves original `unhealthy_since`
/// timestamps for persistent failures, records newly revoked servers immediately, and returns
/// all `LockPubKey`s eligible for committee rotation.
pub(crate) fn apply_health_observations_and_collect_demotions(
    health: &mut StoredAnchorHealth,
    unhealthy_now: &HashSet<String>,
    revoked_now: &HashSet<String>,
    now_secs: u64,
) -> HashSet<LockPubKey> {
    // Clear servers that came back healthy
    health
        .unhealthy_since_by_lock_pub
        .retain(|k, _| unhealthy_now.contains(k));
    for lk in unhealthy_now {
        health
            .unhealthy_since_by_lock_pub
            .entry(lk.clone())
            .or_insert(now_secs);
    }
    for lk in revoked_now {
        health.revoked_lock_pubs.insert(lk.clone());
    }

    let mut failed: HashSet<LockPubKey> = HashSet::new();
    for lk in &health.revoked_lock_pubs {
        if let Ok(pk) = decode_hex_fixed::<32>(lk) {
            failed.insert(pk);
        }
    }
    for (lk, &since) in &health.unhealthy_since_by_lock_pub {
        if now_secs.saturating_sub(since) >= UNHEALTHY_HYSTERESIS_SECS {
            if let Ok(pk) = decode_hex_fixed::<32>(lk) {
                failed.insert(pk);
            }
        }
    }
    failed
}

pub fn record_revoked_servers(
    service: &mut human_money_core::app_service::AppService,
    anchor_id: &[u8; 32],
    notices: &[(LockPubKey, SyncRevocationNotice)],
    expected_servers: &[ServerEntry],
    relocated_lock_pubs: &HashSet<LockPubKey>,
    now_secs: u64,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    if notices.is_empty() {
        return Ok(());
    }
    let anchor_hex = hex::encode(anchor_id);
    let mut lc = load_lifecycle_state(service, password)?;
    let health = lc
        .anchors
        .entry(anchor_hex.clone())
        .or_insert_with(|| StoredAnchorHealth::new(anchor_hex));
    apply_revocation_notices_to_health(
        health,
        notices,
        expected_servers,
        relocated_lock_pubs,
        now_secs,
    );
    save_lifecycle_state(service, &lc, password)
}

fn is_hex_key_revoked(offenders: &humoco_wot::ServerOffenderList, key_hex: &str) -> bool {
    human_money_core::humoco_proto::decode_hex_fixed::<32>(key_hex.trim())
        .is_ok_and(|pk| is_server_key_revoked(offenders, &pk, Some(&pk)))
}

fn push_unique_filtered_url(
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
    revoked_urls: &HashSet<String>,
    raw: &str,
) {
    let trimmed = raw.trim();
    if trimmed.is_empty() || sync_client::validate_sync_url(trimmed).is_err() {
        return;
    }
    let key = trimmed.trim_end_matches('/').to_string();
    if revoked_urls.contains(&key) {
        return;
    }
    if seen.insert(key) {
        out.push(trimmed.to_string());
    }
}

fn collect_did_drop_urls(
    did: &str,
    card_store: &CardStore,
    address_book: Option<&FrontendAddressBook>,
    offenders: &humoco_wot::ServerOffenderList,
    revoked_urls: &HashSet<String>,
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    if let Ok(validated) = human_money_core::ValidatedUserId::parse(did) {
        let pk_bytes: [u8; 32] = validated.public_key_bytes();
        for stored_card in card_store.cards.values() {
            if human_money_core::crypto::get_pubkey_from_user_id(&stored_card.card.payload.did)
                .ok()
                .map(|k| k.to_bytes())
                == Some(pk_bytes)
            {
                for drop_desc in &stored_card.card.payload.drops {
                    if is_hex_key_revoked(offenders, &drop_desc.drop_pub) {
                        continue;
                    }
                    push_unique_filtered_url(out, seen, revoked_urls, &drop_desc.read_url);
                    push_unique_filtered_url(out, seen, revoked_urls, &drop_desc.write_url);
                }
            }
        }
    }
    if let Some(book) = address_book {
        let can_target = crate::state::canonicalize_did(did).ok();
        for contact in book.contacts.values() {
            let matches_did = contact.did.trim() == did.trim()
                || (can_target.is_some()
                    && crate::state::canonicalize_did(&contact.did).ok() == can_target);
            if matches_did {
                for sync in &contact.syncs {
                    if sync.status != "revoked" && !is_hex_key_revoked(offenders, &sync.drop_pub) {
                        push_unique_filtered_url(out, seen, revoked_urls, &sync.read_url);
                        push_unique_filtered_url(out, seen, revoked_urls, &sync.write_url);
                    }
                }
            }
        }
    }
}

/// Executes the 4-stage AnchorManifest Discovery Cascade (`Concept §5.6`):
/// 1. Local `wallet.profile.l2_anchor_manifests` sidecar/cache (0 ms).
/// 2. Creator's CardStore + AddressBook drops (resolved across verified `KeySuccessorAttestation`s).
/// 3. Guarantor Anchor Mirroring drops (`guarantor_dids` resolved across `KeySuccessorAttestation`s).
/// 4. Regional / community Sync servers (`public_syncs`, `l2_probe_cache`, known manifest servers).
///
/// Only accepts manifests cryptographically verifiable from Genesis `anchor_id`, monotonically
/// keeps the highest `revision`, and updates wallet storage via `update_l2_anchor_manifest`.
pub async fn discover_anchor_manifest(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    anchor_id: &[u8; 32],
    creator_did: Option<&str>,
    guarantor_dids: &[String],
    password: Option<&str>,
) -> Result<Option<AnchorManifest>, FrontendError> {
    let anchor_hex = hex::encode(anchor_id);
    let now_secs = sync_client::current_unix_timestamp();

    let (
        mut best_manifest,
        local_rev,
        card_store,
        address_book_opt,
        resolved_creator,
        resolved_guarantors,
        security_policy,
        lifecycle,
        offenders,
    ) = state.with_session_required(
        session,
        "Wallet session changed during anchor discovery",
        |service| {
            let security_policy = state
                .get_or_load_security_policy(service, password)
                .map_err(FrontendError::from)?;
            let lifecycle = state
                .get_or_load_internal_lifecycle(service, password)
                .map_err(FrontendError::from)?;
            let offenders = state.get_or_load_server_offender_list(service, password)?;

            let local_manifest = service
                .with_wallet(|w| w.profile.l2_anchor_manifests.get(&anchor_hex).cloned())
                .map_err(FrontendError::from)?;
            let local_manifest = local_manifest.filter(|m| m.verify_anchor_id(anchor_id).is_ok());
            let local_rev = local_manifest.as_ref().map(|m| m.revision).unwrap_or(0);

            let card_store: CardStore =
                load_store_or_default(service, STORE_MARKET_CARDS, password)
                    .map_err(FrontendError::from)?;
            let address_book_opt: Option<FrontendAddressBook> =
                match state.read_cache_slot_for_service(service, |c| &c.contacts) {
                    Some(cached) => Some(cached),
                    None => load_store_opt(service, STORE_ADDRESS_BOOK, password)
                        .map_err(FrontendError::from)?,
                };

            let resolved_creator = match creator_did {
                Some(c) => {
                    let resolved = resolve_current_did(service, c, now_secs, password)?;
                    Some((c.to_string(), resolved))
                }
                None => None,
            };
            let mut resolved_guarantors: Vec<(String, String)> =
                Vec::with_capacity(guarantor_dids.len());
            for g in guarantor_dids {
                let resolved = resolve_current_did(service, g, now_secs, password)?;
                resolved_guarantors.push((g.clone(), resolved));
            }

            Ok((
                local_manifest,
                local_rev,
                card_store,
                address_book_opt,
                resolved_creator,
                resolved_guarantors,
                security_policy,
                lifecycle,
                offenders,
            ))
        },
    )?;

    let address_book_ref = address_book_opt.as_ref();
    let probe_is_revoked = |probe: &crate::sync_client::FrontendLockServerProbeResult| {
        let lp_revoked =
            human_money_core::humoco_proto::decode_hex_fixed::<32>(probe.lock_pub.trim())
                .is_ok_and(|pk| is_server_key_revoked(&offenders, &pk, None));
        let ap_revoked =
            human_money_core::humoco_proto::decode_hex_fixed::<32>(probe.admin_pub.trim())
                .is_ok_and(|pk| is_server_key_revoked(&offenders, &pk, Some(&pk)));
        lp_revoked || ap_revoked
    };
    let mut revoked_urls: HashSet<String> = HashSet::new();
    for probe in lifecycle.l2_probe_cache.values() {
        if probe_is_revoked(probe) {
            for raw in [&probe.read_url, &probe.write_url] {
                let key = raw.trim().trim_end_matches('/').to_string();
                if !key.is_empty() {
                    revoked_urls.insert(key);
                }
            }
        }
    }
    if let Some(ref m) = best_manifest {
        for srv in m.servers.iter().chain(m.successors.iter()) {
            if is_server_key_revoked(&offenders, &srv.lock_pub, Some(&srv.admin_pub)) {
                for raw in [&srv.read_url, &srv.write_url] {
                    let key = raw.trim().trim_end_matches('/').to_string();
                    if !key.is_empty() {
                        revoked_urls.insert(key);
                    }
                }
            }
        }
    }

    let mut stage_urls: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // Stage 2: Creator CardStore + AddressBook (resolved via KeySuccessorAttestation chain)
    if let Some((orig_creator, curr_creator)) = resolved_creator {
        collect_did_drop_urls(
            &curr_creator,
            &card_store,
            address_book_ref,
            &offenders,
            &revoked_urls,
            &mut stage_urls,
            &mut seen,
        );
        if orig_creator != curr_creator {
            collect_did_drop_urls(
                &orig_creator,
                &card_store,
                address_book_ref,
                &offenders,
                &revoked_urls,
                &mut stage_urls,
                &mut seen,
            );
        }
    }

    // Stage 3: Guarantor Anchor Mirroring
    for (orig_g, curr_g) in resolved_guarantors {
        collect_did_drop_urls(
            &curr_g,
            &card_store,
            address_book_ref,
            &offenders,
            &revoked_urls,
            &mut stage_urls,
            &mut seen,
        );
        if orig_g != curr_g {
            collect_did_drop_urls(
                &orig_g,
                &card_store,
                address_book_ref,
                &offenders,
                &revoked_urls,
                &mut stage_urls,
                &mut seen,
            );
        }
    }

    // Stage 4: Regional / Community servers & locally known manifest servers
    for s in &security_policy.public_syncs {
        if s.enabled && s.status != "revoked" && !is_hex_key_revoked(&offenders, &s.drop_pub) {
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &s.read_url);
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &s.write_url);
        }
    }
    for d in &security_policy.market_selected_syncs {
        if !is_hex_key_revoked(&offenders, &d.drop_pub) {
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &d.read_url);
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &d.write_url);
        }
    }
    for probe in lifecycle.l2_probe_cache.values() {
        if probe.passed && !probe_is_revoked(probe) {
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &probe.read_url);
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &probe.write_url);
        }
    }
    if let Some(ref m) = best_manifest {
        for srv in &m.servers {
            if is_server_key_revoked(&offenders, &srv.lock_pub, Some(&srv.admin_pub)) {
                continue;
            }
            let (resolved_w, resolved_r) = resolve_server_locator(srv, &lifecycle.l2_probe_cache);
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &resolved_r);
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &resolved_w);
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &srv.read_url);
            push_unique_filtered_url(&mut stage_urls, &mut seen, &revoked_urls, &srv.write_url);
        }
    }

    let mut locators_updated = false;
    for base_url in stage_urls {
        if let Ok(Some(candidate)) =
            sync_client::fetch_anchor_manifest_bin(client, &base_url, anchor_id).await
        {
            if candidate.verify_anchor_id(anchor_id).is_ok() {
                match best_manifest.as_mut() {
                    None => {
                        best_manifest = Some(candidate);
                        locators_updated = false;
                    }
                    Some(best) if candidate.revision > best.revision => {
                        best_manifest = Some(candidate);
                        locators_updated = false;
                    }
                    Some(best) if candidate.revision == best.revision => {
                        match best.merge_same_revision_locators(&candidate) {
                            Ok(true) => locators_updated = true,
                            Ok(false) => {}
                            Err(err) => {
                                log::warn!(
                                    "Skipping conflicting same-revision anchor manifest from {base_url}: {err}"
                                );
                            }
                        }
                    }
                    Some(_) => {}
                }
            }
        }
    }

    if let Some(ref found) = best_manifest {
        if found.revision > local_rev || locators_updated {
            state.with_session_required(
                session,
                "Wallet session changed before saving discovered anchor manifest",
                |service| {
                    service
                        .update_l2_anchor_manifest(found.clone(), password)
                        .map_err(FrontendError::from)?;
                    Ok(())
                },
            )?;
        }
    }

    Ok(best_manifest)
}

/// Mirrors a verified `revision >= 2` `AnchorManifest` onto own Sync servers for Guarantor/Creator Anchor Mirroring (§5.6 Stage 3).
pub async fn mirror_manifest_to_own_syncs(
    client: &reqwest::Client,
    security_policy: &SecurityPolicy,
    anchor_id: &[u8; 32],
    manifest: &AnchorManifest,
) {
    if manifest.revision < 2 {
        return;
    }
    let mut urls = HashSet::new();
    for s in &security_policy.public_syncs {
        if s.enabled && s.status != "revoked" && is_lock_admin_trusted(security_policy, &s.drop_pub)
        {
            urls.insert(s.write_url.clone());
        }
    }
    for d in &security_policy.market_selected_syncs {
        if is_lock_admin_trusted(security_policy, &d.drop_pub) {
            urls.insert(d.write_url.clone());
        }
    }
    for write_url in urls {
        let _ =
            sync_client::post_lock_commit_finalize(client, &write_url, anchor_id, manifest).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::humoco_proto::{
        encode_quarter,
        manifest::{AnchorAuthority, NominatedBy},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn build_rev2_for_discovery_test(
        base: &AnchorManifest,
        anchor_id: [u8; 32],
        creator_mig_sk: &SigningKey,
        sk1: &SigningKey,
        sk2: &SigningKey,
        proposed_at: u64,
    ) -> AnchorManifest {
        let retain_q = base.retain_until_quarter;
        let mut proposal = human_money_core::humoco_proto::MigrationProposal {
            anchor_id,
            from_rev: 1,
            to_rev: 2,
            new_threshold: 2,
            new_servers: base.servers.clone(),
            new_successors: vec![],
            retain_until_quarter: retain_q,
            proposed_at,
            initiator: human_money_core::humoco_proto::ProposalInitiator::Creator,
            proposer_sig: None,
            cosigner_cosigs: vec![],
        };
        proposal.proposer_sig = Some(
            creator_mig_sk
                .sign(&proposal.core_digest().unwrap())
                .to_bytes(),
        );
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

    async fn spawn_manifest_mirror(
        m: AnchorManifest,
        hits: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        use std::sync::atomic::Ordering;
        let json = serde_json::to_string(&m).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                if let Some(ref c) = hits {
                    c.fetch_add(1, Ordering::SeqCst);
                }
                let mut buf = [0u8; 4096];
                if s.read(&mut buf).await.unwrap_or(0) == 0 {
                    continue;
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    json.len(),
                    json
                );
                s.write_all(resp.as_bytes()).await.unwrap();
            }
        });
        (format!("http://127.0.0.1:{}/sync.php", addr.port()), task)
    }

    fn discovery_test_probe(
        hex_id: u8,
        url: &str,
        retain_q: u16,
    ) -> crate::sync_client::FrontendLockServerProbeResult {
        crate::sync_client::FrontendLockServerProbeResult {
            write_url: url.to_string(),
            read_url: url.to_string(),
            drop_pub: String::new(),
            admin_pub: String::new(),
            lock_pub: hex::encode([hex_id; 32]),
            delegation_valid: true,
            waf_probe_passed: true,
            selftest_passed: true,
            key_leak_safe: true,
            passed: true,
            latency_ms: 1,
            max_retention_quarter: retain_q,
            pow_base_bits: 0,
            allow_pow_tickets: false,
            ticket_pow_bits: 0,
            inode_warning: false,
            used_inodes: 0,
            max_inodes: 100,
            max_entries_per_bucket: None,
            max_entries_per_bound_bucket: None,
            probed_at_secs: 1,
            delegation: None,
            error: None,
        }
    }

    #[tokio::test]
    async fn discover_anchor_manifest_merges_same_rev_locators_and_skips_conflicting_mirror() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
            "discover_same_rev_merge",
        ));
        let pw = "pw-disc-merge";
        let (mut svc, _) = human_money_core::test_utils::setup_service_with_profile(
            &dir.0,
            &human_money_core::test_utils::ACTORS.alice,
            "Alice",
            pw,
        );
        svc.unlock_session(pw, 300).unwrap();

        let sk1 = SigningKey::from_bytes(&[81u8; 32]);
        let sk2 = SigningKey::from_bytes(&[82u8; 32]);
        let creator_mig_sk = SigningKey::from_bytes(&[83u8; 32]);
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
            successors: vec![],
            authority: AnchorAuthority {
                creator_mig_pub: creator_mig_sk.verifying_key().to_bytes(),
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let anchor_id = base.rev1_anchor_id().unwrap();
        let rev2_local = build_rev2_for_discovery_test(
            &base,
            anchor_id,
            &creator_mig_sk,
            &sk1,
            &sk2,
            1_760_050_000,
        );
        let rev2_bad = build_rev2_for_discovery_test(
            &base,
            anchor_id,
            &creator_mig_sk,
            &sk1,
            &sk2,
            1_760_060_000,
        );
        svc.update_l2_anchor_manifest(rev2_local.clone(), Some(pw))
            .unwrap();

        let mut rev2_good = rev2_local.clone();
        rev2_good.servers[1].write_url = "https://s2-relocated.example/sync.php".to_string();
        rev2_good.servers[1].read_url = "https://s2-relocated.example/d".to_string();
        rev2_good.servers[1].locator_issued_at = 1_760_055_000;
        let msg = human_money_core::humoco_proto::format_lock_delegate_message(
            &rev2_good.servers[1].admin_pub,
            &rev2_good.servers[1].lock_pub,
            &rev2_good.servers[1].write_url,
            &rev2_good.servers[1].read_url,
            rev2_good.servers[1].locator_issued_at,
        );
        rev2_good.servers[1].locator_sig = sk2.sign(msg.as_bytes()).to_bytes();

        let revoked_hits = std::sync::Arc::new(AtomicUsize::new(0));
        let offenders = humoco_wot::ServerOffenderList {
            revoked_lock_pubs: std::collections::BTreeSet::from([[0xCCu8; 32]]),
            ..Default::default()
        };
        crate::l2_lifecycle::save_server_offender_list(&mut svc, &offenders, Some(pw)).unwrap();

        let (url_bad, t_bad) = spawn_manifest_mirror(rev2_bad, None).await;
        let (url_good, t_good) = spawn_manifest_mirror(rev2_good.clone(), None).await;
        let (url_revoked, t_revoked) =
            spawn_manifest_mirror(rev2_good, Some(std::sync::Arc::clone(&revoked_hits))).await;

        let mut lc = crate::settings::InternalLifecycleState::default();
        lc.l2_probe_cache.insert(
            "00_bad_mirror".into(),
            discovery_test_probe(0xAA, &url_bad, retain_q),
        );
        lc.l2_probe_cache.insert(
            "01_good_mirror".into(),
            discovery_test_probe(0xBB, &url_good, retain_q),
        );
        lc.l2_probe_cache.insert(
            "02_revoked_mirror".into(),
            discovery_test_probe(0xCC, &url_revoked, retain_q),
        );

        let state = AppState::new(svc);
        state.set_cached_internal_lifecycle(Some(lc));
        let session = state.begin_session_op().unwrap();
        let client = reqwest::Client::new();

        let found =
            discover_anchor_manifest(&state, &session, &client, &anchor_id, None, &[], Some(pw))
                .await
                .unwrap()
                .expect("manifest discovered");
        assert_eq!(found.revision, 2);
        assert_eq!(
            found.servers[1].write_url,
            "https://s2-relocated.example/sync.php"
        );
        assert_eq!(revoked_hits.load(Ordering::SeqCst), 0);

        let cached_url = state
            .lock_service()
            .unwrap()
            .with_wallet(|w| {
                w.profile.l2_anchor_manifests[&hex::encode(anchor_id)].servers[1]
                    .write_url
                    .clone()
            })
            .unwrap();
        assert_eq!(cached_url, "https://s2-relocated.example/sync.php");
        t_bad.abort();
        t_good.abort();
        t_revoked.abort();
    }
}
