use super::overview::probe_known_sync_sources_into_cache;
use super::sources::*;
use std::collections::HashMap;
use std::time::Duration;

use human_money_core::humoco_proto::manifest::{AnchorAuthority, AnchorManifest, ServerEntry};
use human_money_core::services::l2_gateway;
use rand::RngCore;

use crate::{
    models::FrontendError,
    services::common::normalize_sync_url,
    sync_client::{self, FrontendLockServerProbeResult, LockTicketAuth},
    AppState,
};

pub(crate) struct AssembledAutoCommittee {
    pub anchor_id: [u8; 32],
    pub lock_pubs: Vec<String>,
    pub threshold: u8,
    pub source: &'static str, // "live" | "cached"
}

pub(crate) struct BoundCosignerCommitteeSetup {
    pub anchor_id: [u8; 32],
    pub anchor_nonce: [u8; 32],
    pub manifest: AnchorManifest,
    pub lock_pubs: Vec<String>,
    pub threshold: u8,
    pub auth_candidates: Vec<(ServerEntry, LockTicketAuth, bool, u32)>,
}

pub(crate) async fn fetch_tickets_for_server_subset(
    client: &reqwest::Client,
    anchor_id: [u8; 32],
    retain_until_quarter: u16,
    bound_root_slot: Option<[u8; 32]>,
    subset: Vec<(ServerEntry, LockTicketAuth, bool, u32)>,
) -> (
    Vec<human_money_core::humoco_proto::GenesisTicket>,
    Vec<(ServerEntry, LockTicketAuth, bool, u32)>,
    Vec<(String, String)>,
    bool,
) {
    let mut set = tokio::task::JoinSet::new();
    for (idx, (srv, auth, allow_pow, pow_bits)) in subset.into_iter().enumerate() {
        let c = client.clone();
        let wurl = srv.write_url.clone();
        let expected_lp = srv.lock_pub;
        set.spawn(async move {
            let mut active_auth = auth;
            let mut res = tokio::time::timeout(
                Duration::from_secs(3),
                sync_client::request_genesis_ticket_with_slot(
                    &c,
                    &wurl,
                    expected_lp,
                    &anchor_id,
                    retain_until_quarter,
                    active_auth.clone(),
                    bound_root_slot,
                ),
            )
            .await
            .map_err(|_| {
                sync_client::SyncClientError::Transport("GenesisTicket request timeout".to_string())
            })
            .and_then(|r| r);

            if let Err(ref sync_err) = res {
                let is_auth_reject = matches!(sync_err.http_status(), Some(401 | 403));
                if is_auth_reject
                    && allow_pow
                    && pow_bits <= human_money_core::humoco_proto::crypto::MAX_LOCK_POW_BITS
                    && !matches!(active_auth, LockTicketAuth::Pow { .. })
                {
                    let fallback_auth = LockTicketAuth::Pow { pow_bits };
                    let fallback_res = tokio::time::timeout(
                        Duration::from_secs(4),
                        sync_client::request_genesis_ticket_with_slot(
                            &c,
                            &wurl,
                            expected_lp,
                            &anchor_id,
                            retain_until_quarter,
                            fallback_auth.clone(),
                            bound_root_slot,
                        ),
                    )
                    .await
                    .map_err(|_| {
                        sync_client::SyncClientError::Transport(
                            "GenesisTicket PoW fallback timeout".to_string(),
                        )
                    })
                    .and_then(|r| r);
                    if fallback_res.is_ok() {
                        active_auth = fallback_auth;
                    }
                    res = fallback_res;
                }
            }
            (idx, srv, active_auth, allow_pow, pow_bits, res)
        });
    }
    let mut succeeded_indexed = Vec::new();
    let mut surviving_indexed = Vec::new();
    let mut failed_servers = Vec::new();
    let mut had_failure = false;
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok((idx, srv, auth, allow_pow, pow_bits, Ok(ticket))) => {
                succeeded_indexed.push((idx, ticket));
                surviving_indexed.push((idx, (srv, auth, allow_pow, pow_bits)));
            }
            Ok((_, srv, _, _, _, Err(sync_err))) => {
                had_failure = true;
                failed_servers.push((hex::encode(srv.lock_pub), sync_err.to_string()));
            }
            Err(_) => {
                had_failure = true;
            }
        }
    }
    succeeded_indexed.sort_by_key(|(idx, _)| *idx);
    surviving_indexed.sort_by_key(|(idx, _)| *idx);
    let succeeded = succeeded_indexed.into_iter().map(|(_, t)| t).collect();
    let surviving = surviving_indexed
        .into_iter()
        .map(|(_, item)| item)
        .collect();
    (succeeded, surviving, failed_servers, had_failure)
}

pub(super) struct AutoCommitteeSpec {
    creator_mig_pub: [u8; 32],
    anchor_nonce: [u8; 32],
    retain_until_quarter: u16,
}

pub(super) async fn mint_and_register_committee(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    spec: AutoCommitteeSpec,
    candidates: Vec<(ServerEntry, LockTicketAuth, bool, u32)>,
    password: Option<&str>,
) -> Result<Option<[u8; 32]>, FrontendError> {
    let AutoCommitteeSpec {
        creator_mig_pub,
        anchor_nonce,
        retain_until_quarter,
    } = spec;
    if candidates.is_empty() {
        log::debug!("No L2 committee candidates available");
        return Ok(None);
    }
    log::debug!(
        "Minting L2 committee with {} candidate(s) (quarter={})",
        candidates.len(),
        retain_until_quarter
    );

    let now_secs = sync_client::current_unix_timestamp();
    let try_batch = |subset: &[(ServerEntry, LockTicketAuth, bool, u32)]| {
        let (active, succ, threshold) =
            split_active_and_successors(subset.to_vec(), |(s, _, _, _)| (s.admin_pub, s.lock_pub))?;
        let servers: Vec<ServerEntry> = active.iter().map(|(s, _, _, _)| s.clone()).collect();
        let successors: Vec<ServerEntry> = succ.into_iter().map(|(s, _, _, _)| s).collect();
        let manifest = AnchorManifest {
            revision: 1,
            threshold,
            servers,
            successors,
            authority: AnchorAuthority {
                creator_mig_pub,
                cosigner_mig_pubs: Vec::new(),
            },
            migration_chain: Vec::new(),
            issued_at_ms: now_secs.saturating_mul(1000),
            retain_until_quarter,
        };
        let aid = manifest.rev1_anchor_id().ok()?;
        Some((manifest, aid, active))
    };

    let Some((manifest, anchor_id, active_candidates)) = try_batch(&candidates) else {
        return Ok(None);
    };

    let (tickets1, surviving1, mut all_failed, had_failure1) = fetch_tickets_for_server_subset(
        client,
        anchor_id,
        retain_until_quarter,
        None,
        active_candidates.clone(),
    )
    .await;

    let final_pair = if !had_failure1 && tickets1.len() == manifest.servers.len() {
        Some((manifest, tickets1))
    } else {
        let failed_locks: std::collections::HashSet<[u8; 32]> = all_failed
            .iter()
            .filter_map(|(hex_lp, _)| {
                human_money_core::humoco_proto::decode_hex_fixed::<32>(hex_lp).ok()
            })
            .collect();
        let remaining_candidates: Vec<_> = candidates
            .into_iter()
            .filter(|(s, _, _, _)| !failed_locks.contains(&s.lock_pub))
            .collect();
        if !surviving1.is_empty() && !remaining_candidates.is_empty() {
            if let Some((retry_manifest, retry_aid, retry_active)) =
                try_batch(&remaining_candidates)
            {
                let (tickets2, _surv2, failed2, had_failure2) = fetch_tickets_for_server_subset(
                    client,
                    retry_aid,
                    retain_until_quarter,
                    None,
                    retry_active,
                )
                .await;
                all_failed.extend(failed2);
                if !had_failure2 && tickets2.len() == retry_manifest.servers.len() {
                    Some((retry_manifest, tickets2))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    };

    if !all_failed.is_empty() {
        let _ = state.mutate_internal_lifecycle_for_session(session, password, |lc| {
            let mut changed = false;
            for (lock_hex, err_msg) in &all_failed {
                if let Some(cached) = lc.l2_probe_cache.get_mut(lock_hex) {
                    cached.passed = false;
                    cached.probed_at_secs = now_secs;
                    cached.error = Some(err_msg.clone());
                    changed = true;
                }
            }
            changed
        });
    }

    let Some((chosen_manifest, chosen_tickets)) = final_pair else {
        log::warn!(
            "Failed to assemble L2 committee quorum ({} server failure(s))",
            all_failed.len()
        );
        return Ok(None);
    };

    let saved_id = state
        .with_session(session, |service| {
            service
                .register_l2_anchor_template_with_nonce(
                    chosen_manifest,
                    chosen_tickets,
                    Some(&anchor_nonce),
                    password,
                )
                .map_err(FrontendError::from)
        })?
        .ok_or_else(|| {
            FrontendError::from("Active wallet session changed before anchor save".to_string())
        })?;

    Ok(Some(saved_id))
}

pub(super) async fn gather_committee_candidates(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    req_quarter: u16,
    force_reprobe: bool,
    password: Option<&str>,
) -> Result<
    (
        Vec<(ServerEntry, LockTicketAuth, bool, u32)>,
        [u8; 32],
        [u8; 32],
    ),
    FrontendError,
> {
    let (sources, policy, lifecycle, offenders) = state.with_session_required(
        session,
        "Wallet session changed before preparing lock committee candidates",
        |service| {
            let policy = state
                .get_or_load_security_policy(service, password)
                .map_err(FrontendError::from)?;
            let lifecycle = state
                .get_or_load_internal_lifecycle(service, password)
                .map_err(FrontendError::from)?;
            let offenders = state.get_or_load_server_offender_list(service, password)?;
            let sources = collect_known_sync_sources(state, service, &policy, password);
            Ok((sources, policy, lifecycle, offenders))
        },
    )?;

    let now_secs = sync_client::current_unix_timestamp();
    let cached_urls: HashMap<String, &FrontendLockServerProbeResult> = lifecycle
        .l2_probe_cache
        .values()
        .map(|p| (normalize_sync_url(&p.write_url), p))
        .collect();
    let need_probe: Vec<KnownSyncSource> = if force_reprobe {
        sources.clone()
    } else {
        sources
            .iter()
            .filter(|src| {
                let norm = normalize_sync_url(&src.write_url);
                match cached_urls.get(&norm) {
                    None => true,
                    Some(p) => !p.passed && now_secs.saturating_sub(p.probed_at_secs) >= 60,
                }
            })
            .cloned()
            .collect()
    };
    if !need_probe.is_empty() {
        probe_known_sync_sources_into_cache(state, session, client, &need_probe, password).await?;
    }

    let mut anchor_nonce = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut anchor_nonce);

    let (creator_mig_pub, ranked_pairs) = state.with_session_required(
        session,
        "Wallet session changed while assembling lock committee",
        |service| {
            let creator_mig_pub = service
                .with_wallet_and_identity(|_, id| {
                    l2_gateway::derive_anchor_mig_signing_key(id, &anchor_nonce)
                        .map(|k| k.verifying_key().to_bytes())
                })
                .map_err(FrontendError::from)?
                .map_err(FrontendError::from)?;

            let fresh_lc = state
                .get_or_load_internal_lifecycle(service, password)
                .map_err(FrontendError::from)?;
            let expected = select_expected_candidates_from_lifecycle(
                state,
                service,
                &policy,
                &fresh_lc,
                &offenders,
                &sources,
                req_quarter,
                password,
            )?;
            let mut out = Vec::with_capacity(expected.len());
            for (srv, probe) in expected {
                if let Some(auth) =
                    resolve_ticket_auth_for_server(service, &policy, &probe, password)?
                {
                    out.push((srv, auth, probe.allow_pow_tickets, probe.ticket_pow_bits));
                }
            }
            Ok((creator_mig_pub, out))
        },
    )?;

    Ok((ranked_pairs, creator_mig_pub, anchor_nonce))
}

pub(crate) async fn assemble_auto_committee_for_voucher(
    state: &AppState,
    session: &crate::session::SessionToken,
    deletable_ms: u64,
    force_reprobe: bool,
    password: Option<&str>,
) -> Result<Option<AssembledAutoCommittee>, FrontendError> {
    let req_quarter = required_retention_quarter(deletable_ms)?;
    let client = sync_client::create_sync_probe_client();

    let (candidates, creator_mig_pub, anchor_nonce) = gather_committee_candidates(
        state,
        session,
        &client,
        req_quarter,
        force_reprobe,
        password,
    )
    .await?;

    if !candidates.is_empty() {
        let min_active = tiered_committee_size_and_threshold(candidates.len())
            .map(|(n, _)| n)
            .unwrap_or(0);
        if let Ok(Some(reused)) = state.with_session_required(
            session,
            "Wallet session changed during online series anchor reuse check",
            |service| {
                let policy = state
                    .get_or_load_security_policy(service, password)
                    .map_err(FrontendError::from)?;
                let lifecycle = state
                    .get_or_load_internal_lifecycle(service, password)
                    .map_err(FrontendError::from)?;
                let offenders = state.get_or_load_server_offender_list(service, password)?;
                Ok(find_reusable_online_series_anchor(
                    service,
                    &policy,
                    &lifecycle,
                    &offenders,
                    deletable_ms,
                    min_active,
                    password,
                )
                .map(|(aid, m)| {
                    let mut pks: Vec<String> =
                        m.servers.iter().map(|s| hex::encode(s.lock_pub)).collect();
                    pks.sort();
                    AssembledAutoCommittee {
                        anchor_id: aid,
                        lock_pubs: pks,
                        threshold: m.threshold,
                        source: "live",
                    }
                }))
            },
        ) {
            return Ok(Some(reused));
        }

        if let Some(aid) = mint_and_register_committee(
            state,
            session,
            &client,
            AutoCommitteeSpec {
                creator_mig_pub,
                anchor_nonce,
                retain_until_quarter: req_quarter,
            },
            candidates,
            password,
        )
        .await?
        {
            let meta = state.with_session_required(
                session,
                "Wallet session changed after registering live L2 committee",
                |service| {
                    let aid_hex = hex::encode(aid);
                    service
                        .with_wallet(|w| {
                            w.profile.l2_anchor_manifests.get(&aid_hex).map(|m| {
                                let mut pks: Vec<String> =
                                    m.servers.iter().map(|s| hex::encode(s.lock_pub)).collect();
                                pks.sort();
                                (pks, m.threshold)
                            })
                        })
                        .map_err(FrontendError::from)
                },
            )?;
            if let Some((lock_pubs, threshold)) = meta {
                return Ok(Some(AssembledAutoCommittee {
                    anchor_id: aid,
                    lock_pubs,
                    threshold,
                    source: "live",
                }));
            }
        }
    }

    // Offline / unreachable fallback: reuse any cached rev1 creator-owned anchor covering `deletable_ms`
    let fallback = state.with_session_required(
        session,
        "Wallet session changed during offline anchor fallback lookup",
        |service| {
            let policy = state
                .get_or_load_security_policy(service, password)
                .map_err(FrontendError::from)?;
            let offenders = state.get_or_load_server_offender_list(service, password)?;
            Ok(
                find_reusable_offline_anchor(service, &policy, &offenders, deletable_ms, password)
                    .map(|(aid, m)| {
                        let mut pks: Vec<String> =
                            m.servers.iter().map(|s| hex::encode(s.lock_pub)).collect();
                        pks.sort();
                        AssembledAutoCommittee {
                            anchor_id: aid,
                            lock_pubs: pks,
                            threshold: m.threshold,
                            source: "cached",
                        }
                    }),
            )
        },
    )?;
    Ok(fallback)
}

pub(crate) async fn prewarm_offline_anchor_if_missing(
    state: &AppState,
    session: &crate::session::SessionToken,
    client: &reqwest::Client,
    password: Option<&str>,
) {
    let horizon_ms = sync_client::current_unix_timestamp()
        .saturating_add(5 * 365 * 86_400)
        .saturating_mul(1000);
    let Ok(req_quarter) = required_retention_quarter(horizon_ms) else {
        return;
    };

    let already_cached = state
        .with_session(session, |service| {
            let policy = state
                .get_or_load_security_policy(service, password)
                .map_err(FrontendError::from)?;
            let offenders = state.get_or_load_server_offender_list(service, password)?;
            Ok(
                find_reusable_offline_anchor(service, &policy, &offenders, horizon_ms, password)
                    .is_some(),
            )
        })
        .ok()
        .flatten()
        .unwrap_or(true);
    if already_cached {
        return;
    }

    if let Ok((candidates, creator_mig_pub, anchor_nonce)) =
        gather_committee_candidates(state, session, client, req_quarter, false, password).await
    {
        if !candidates.is_empty() {
            let _ = mint_and_register_committee(
                state,
                session,
                client,
                AutoCommitteeSpec {
                    creator_mig_pub,
                    anchor_nonce,
                    retain_until_quarter: req_quarter,
                },
                candidates,
                password,
            )
            .await;
        }
    }
}

pub(crate) async fn prewarm_l2_checkout_impl(state: &AppState) -> Result<(), FrontendError> {
    state.authorize(crate::state::RequiredAccess::Unlocked, None)?;
    let policy = state.get_or_load_security_policy_locked(None)?;
    let lifecycle = state.get_or_load_internal_lifecycle_locked(None)?;
    let mut urls = Vec::new();
    for s in &policy.public_syncs {
        if s.enabled && s.status != "revoked" {
            urls.push(s.write_url.clone());
        }
    }
    for d in &policy.market_selected_syncs {
        urls.push(d.write_url.clone());
    }
    for probe in lifecycle.l2_probe_cache.values() {
        if probe.passed {
            urls.push(probe.write_url.clone());
        }
    }
    let client = sync_client::create_sync_probe_client();
    crate::gateway_resolver::prewarm_lock_urls(&client, &urls).await;
    Ok(())
}

/// Builds and registers a fresh bound rev1 `AnchorManifest` for a co-signed voucher.
/// NEVER reuses a series anchor. Extracts co-signer veto keys (`cosigner_mig_pubs`) and probes
/// co-signer sync servers from the address book, ensuring `creator_nominated_count < threshold`.
pub(crate) async fn assemble_bound_cosigner_committee_manifest(
    state: &AppState,
    session: &crate::session::SessionToken,
    deletable_ms: u64,
    cosigner_dids: &[String],
    force_reprobe: bool,
    password: Option<&str>,
) -> Result<Option<BoundCosignerCommitteeSetup>, FrontendError> {
    use crate::gateway_resolver::{sybil_fold_committee, SybilServerCandidate};
    use human_money_core::humoco_proto::manifest::NominatedBy;

    if cosigner_dids.is_empty() {
        return Ok(None);
    }

    let req_quarter = required_retention_quarter(deletable_ms)?;
    let client = sync_client::create_sync_probe_client();

    let (cosigner_mig_pubs, cosigner_sources, cosigner_sync_urls_by_idx) = state
        .with_session_required(
            session,
            "Wallet session changed while resolving co-signer veto keys",
            |service| {
                let book: crate::models::FrontendAddressBook = crate::state::load_store_or_default(
                    service,
                    crate::state::STORE_ADDRESS_BOOK,
                    password,
                )
                .map_err(FrontendError::from)?;
                let mut mig_pubs: Vec<[u8; 32]> = Vec::with_capacity(cosigner_dids.len());
                let mut extra_sources: Vec<KnownSyncSource> = Vec::new();
                let mut urls_by_idx: Vec<Vec<(String, String)>> =
                    Vec::with_capacity(cosigner_dids.len());

                for did in cosigner_dids {
                    let contact =
                        crate::state::find_contact_in_book(&book, did).ok_or_else(|| {
                            FrontendError::with_code(
                                "error.voucher.cosignerNotFound",
                                format!("Selected co-signer {} was not found in contacts.", did),
                            )
                        })?;
                    let veto_hex = contact.cosigner_veto_pub.as_deref().ok_or_else(|| {
                        FrontendError::with_code(
                            "error.voucher.cosignerMissingVetoKey",
                            format!(
                                "Contact {} has not published a co-signer protection key yet.",
                                did
                            ),
                        )
                    })?;
                    let veto_pub =
                        human_money_core::humoco_proto::decode_hex_fixed::<32>(veto_hex.trim())
                            .map_err(|_| {
                                FrontendError::with_code(
                                    "error.voucher.cosignerMissingVetoKey",
                                    format!(
                                        "Contact {} has an invalid co-signer protection key.",
                                        did
                                    ),
                                )
                            })?;
                    mig_pubs.push(veto_pub);

                    let mut sync_list = Vec::new();
                    for d in &contact.syncs {
                        let wu = d.write_url.trim().to_string();
                        if wu.is_empty() {
                            continue;
                        }
                        let dp = d.drop_pub.trim().to_ascii_lowercase();
                        sync_list.push((dp.clone(), wu.clone()));
                        extra_sources.push(KnownSyncSource {
                            write_url: wu,
                            read_url: d.read_url.trim().to_string(),
                            admin_pub: dp,
                            source: "circle",
                            priority: 1,
                        });
                    }
                    urls_by_idx.push(sync_list);
                }
                Ok((mig_pubs, extra_sources, urls_by_idx))
            },
        )?;

    if !cosigner_sources.is_empty() {
        let _ = probe_known_sync_sources_into_cache(
            state,
            session,
            &client,
            &cosigner_sources,
            password,
        )
        .await;
    }

    let (creator_candidates, creator_mig_pub, anchor_nonce) = gather_committee_candidates(
        state,
        session,
        &client,
        req_quarter,
        force_reprobe,
        password,
    )
    .await?;

    type BoundCosignerLookup = (
        Vec<(ServerEntry, bool)>,
        HashMap<[u8; 32], (LockTicketAuth, bool, u32)>,
    );
    let (combined_servers, auth_by_lock): BoundCosignerLookup = state.with_session_required(
        session,
        "Wallet session changed while assembling co-signer committee",
        |service| {
            let policy = state
                .get_or_load_security_policy(service, password)
                .map_err(FrontendError::from)?;
            let fresh_lc = state
                .get_or_load_internal_lifecycle(service, password)
                .map_err(FrontendError::from)?;
            let offenders = state.get_or_load_server_offender_list(service, password)?;

            let mut auth_map: HashMap<[u8; 32], (LockTicketAuth, bool, u32)> = HashMap::new();
            let mut entries: Vec<(u8, ServerEntry, bool)> = Vec::new();
            let mut seen_locks: std::collections::HashSet<[u8; 32]> =
                std::collections::HashSet::new();

            // 1. Add healthy co-signer contact servers tagged NominatedBy::Cosigner(idx)
            for (idx, pairs) in cosigner_sync_urls_by_idx.iter().enumerate() {
                let mut cosigner_count = 0usize;
                for probe in fresh_lc.l2_probe_cache.values() {
                    if cosigner_count >= 2 {
                        break;
                    }
                    if !probe.passed
                        || !probe.delegation_valid
                        || probe.max_retention_quarter < req_quarter
                    {
                        continue;
                    }
                    let matches_contact = pairs.iter().any(|(dp, wu)| {
                        matches_sync_endpoint(dp, wu, &probe.admin_pub, &probe.write_url)
                    });
                    if !matches_contact {
                        continue;
                    }
                    let Ok(lp) =
                        human_money_core::humoco_proto::decode_hex_fixed::<32>(&probe.lock_pub)
                    else {
                        continue;
                    };
                    let Ok(ap) =
                        human_money_core::humoco_proto::decode_hex_fixed::<32>(&probe.admin_pub)
                    else {
                        continue;
                    };
                    if crate::l2_lifecycle::is_server_key_revoked(&offenders, &lp, Some(&ap))
                        || seen_locks.contains(&lp)
                    {
                        continue;
                    }
                    let nom = NominatedBy::Cosigner(u8::try_from(idx).unwrap_or(0));
                    if let Some(srv) = probe.to_server_entry(nom) {
                        if let Ok(Some(auth)) =
                            resolve_ticket_auth_for_server(service, &policy, probe, password)
                        {
                            auth_map
                                .insert(lp, (auth, probe.allow_pow_tickets, probe.ticket_pow_bits));
                        }
                        seen_locks.insert(lp);
                        entries.push((0, srv, false));
                        cosigner_count += 1;
                    }
                }
            }

            // 2. Append creator/community candidates
            for (srv, auth, allow_pow, pow_bits) in creator_candidates {
                if seen_locks.insert(srv.lock_pub) {
                    auth_map.insert(srv.lock_pub, (auth, allow_pow, pow_bits));
                    entries.push((1, srv, true));
                }
            }

            let cands: Vec<SybilServerCandidate> = entries
                .iter()
                .map(|(_, s, _)| SybilServerCandidate {
                    write_url: s.write_url.clone(),
                    lock_pub: s.lock_pub,
                    admin_pub: Some(s.admin_pub),
                    asn: None,
                })
                .collect();
            let folded = sybil_fold_committee(&cands);
            let allowed: std::collections::HashSet<[u8; 32]> =
                folded.into_iter().map(|c| c.lock_pub).collect();
            let filtered: Vec<(ServerEntry, bool)> = entries
                .into_iter()
                .filter(|(_, s, _)| allowed.contains(&s.lock_pub))
                .map(|(_, s, is_creator_pool)| (s, is_creator_pool))
                .take(7)
                .collect();
            Ok((filtered, auth_map))
        },
    )?;

    let Some((active_n, threshold)) = tiered_committee_size_and_threshold(combined_servers.len())
    else {
        return Ok(None);
    };

    let has_cosigner_keys = !cosigner_mig_pubs.is_empty();
    let max_creator_nominated = if has_cosigner_keys {
        usize::from(threshold).saturating_sub(1)
    } else {
        active_n
    };

    // Reorder so co-signer servers + capped Creator servers + community fill active slots cleanly
    let mut cosigner_pool: Vec<(ServerEntry, bool)> = Vec::new();
    let mut creator_pool: Vec<(ServerEntry, bool)> = Vec::new();
    for item in combined_servers {
        if item.1 {
            creator_pool.push(item);
        } else {
            cosigner_pool.push(item);
        }
    }

    let mut ordered: Vec<ServerEntry> = Vec::with_capacity(active_n + 2);
    let mut creator_used = 0usize;
    let mut creator_iter = creator_pool.into_iter();
    let mut remaining_creator: Vec<ServerEntry> = Vec::new();

    // First up to max_creator_nominated Creator-tagged servers so creator participates if online
    while creator_used < max_creator_nominated {
        if let Some((srv, _)) = creator_iter.next() {
            ordered.push(srv);
            creator_used += 1;
        } else {
            break;
        }
    }
    for (mut srv, _) in creator_iter {
        if has_cosigner_keys {
            // Re-tag extra independent community servers as Cosigner(0) when needed
            // so creator_nominated_count stays strictly < threshold.
            srv.nominated_by = NominatedBy::Cosigner(0);
        }
        remaining_creator.push(srv);
    }

    for (srv, _) in cosigner_pool {
        ordered.push(srv);
    }
    ordered.extend(remaining_creator);

    let Some((servers, successors, final_threshold)) =
        split_active_and_successors(ordered, |s| (s.admin_pub, s.lock_pub))
    else {
        return Ok(None);
    };
    let creator_nominated_in_active = servers
        .iter()
        .filter(|s| matches!(s.nominated_by, NominatedBy::Creator))
        .count();
    if cosigner_mig_pubs.is_empty() || creator_nominated_in_active >= usize::from(final_threshold) {
        return Ok(None);
    }

    let now_secs = sync_client::current_unix_timestamp();
    let manifest = AnchorManifest {
        revision: 1,
        threshold: final_threshold,
        servers,
        successors,
        authority: AnchorAuthority {
            creator_mig_pub,
            cosigner_mig_pubs,
        },
        migration_chain: Vec::new(),
        issued_at_ms: now_secs.saturating_mul(1000),
        retain_until_quarter: req_quarter,
    };
    let anchor_id = manifest
        .rev1_anchor_id()
        .map_err(|e| FrontendError::from(format!("Invalid bound cosigner manifest: {}", e)))?;
    manifest
        .validate()
        .map_err(|e| FrontendError::from(format!("Co-signer manifest validation failed: {}", e)))?;

    let mut lock_pubs: Vec<String> = manifest
        .servers
        .iter()
        .map(|s| hex::encode(s.lock_pub))
        .collect();
    lock_pubs.sort();

    let auth_candidates: Vec<(ServerEntry, LockTicketAuth, bool, u32)> = manifest
        .servers
        .iter()
        .filter_map(|srv| {
            auth_by_lock
                .get(&srv.lock_pub)
                .map(|(auth, allow_pow, pow_bits)| {
                    (srv.clone(), auth.clone(), *allow_pow, *pow_bits)
                })
        })
        .collect();

    state.with_session_required(
        session,
        "Active wallet session changed before saving co-signer manifest",
        |service| {
            service
                .register_l2_anchor_template_with_nonce(
                    manifest.clone(),
                    Vec::new(),
                    Some(&anchor_nonce),
                    password,
                )
                .map_err(FrontendError::from)?;
            Ok(())
        },
    )?;

    Ok(Some(BoundCosignerCommitteeSetup {
        anchor_id,
        anchor_nonce,
        manifest,
        lock_pubs,
        threshold: final_threshold,
        auth_candidates,
    }))
}

pub(crate) async fn fetch_and_register_bound_tickets_for_voucher(
    state: &AppState,
    session: &crate::session::SessionToken,
    setup: BoundCosignerCommitteeSetup,
    init_t_id: &str,
    password: Option<&str>,
) {
    if setup.auth_candidates.is_empty() {
        return;
    }
    let Ok(ds) =
        human_money_core::services::crypto::decode_bs58_fixed::<32>(init_t_id, "init.t_id")
    else {
        return;
    };
    let root_slot = human_money_core::humoco_proto::derive_slot(&setup.anchor_id, &ds);
    let client = sync_client::create_sync_probe_client();
    let (tickets, _, _, _) = fetch_tickets_for_server_subset(
        &client,
        setup.anchor_id,
        setup.manifest.retain_until_quarter,
        Some(root_slot),
        setup.auth_candidates,
    )
    .await;
    if tickets.is_empty() {
        return;
    }
    let _ = state.with_session(session, |service| {
        let _ = service.register_l2_anchor_template_with_nonce(
            setup.manifest,
            tickets,
            Some(&setup.anchor_nonce),
            password,
        );
        Ok::<(), FrontendError>(())
    });
}
