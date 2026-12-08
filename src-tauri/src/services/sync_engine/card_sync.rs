use std::collections::{BTreeMap, HashMap, HashSet};

use human_money_core::app_service::AppService;
use human_money_core::models::conflict::TrustStatus;
use sha2::Digest;

use crate::models::{
    FrontendAddressBook, FrontendDiscoveredSync, FrontendError, FrontendSyncDescriptor,
    StoredOwnMarketProfile,
};
use crate::services::common::{
    canonical_drop_pub_hex, normalize_sync_url, DropChannelSigner, SyncIdentityContext,
};
use crate::services::market_service::sync_own_card_drops_on_settings_change;
use crate::services::recovery_service::enqueue_guardian_locator_updates_if_configured;
use crate::services::sync_endpoints::{
    descriptors_compatible_for_policy, descriptors_overlap, is_endpoint_revoked,
    resolve_active_prioritized_sync_descriptors, resolve_all_sync_candidates,
    sanitize_untrusted_sync_descriptors, sync_endpoint_key, validate_upload_sync_descriptor,
};
use crate::session::SessionToken;
use crate::settings::{
    SecurityPolicy, UiPreferences, SYNC_BASE_MAX_AGE_SECS, SYNC_CARD_MAX_BYTES, SYNC_HEARTBEAT_SECS,
};
use crate::state::{
    apply_revocation_notice, apply_revocation_notice_to_address_book, canonicalize_did,
    clear_revocation, is_revocation_effective, load_store_or_default, save_store, AppState,
    ProfileBatchCommit, StoredSyncState, STORE_ADDRESS_BOOK, STORE_MARKET_CARDS, STORE_MARKET_SYNC,
};
use crate::sync_client::{self, PutSlotOutcome, SyncRevocationNotice};

use super::admin::load_stored_sync_admin_opt;
use super::channel_reader::{
    collect_upload_targets_for_channel, delete_delta_card_slot, ensure_cached_channel_max_bytes,
    save_channel_max_bytes_updates,
};
use super::media_sync::{seal_active_ad_media_blobs, upload_media_blobs_to_target};

const DELTA_MAX_BYTES: usize = 32 * 1024;
const DISCOVERY_PROBE_COOLDOWN_SECS: u64 = 24 * 3600;

pub(crate) struct CardUploadOutcome {
    pub active_media_blob_ids: HashSet<String>,
    pub pruned_sent_log_ids: Vec<String>,
}

struct CardUploadContext {
    own_card_opt: Option<humoco_market::SdCard>,
    readers: Vec<ed25519_dalek::VerifyingKey>,
    evicted_reader_keys: Vec<ed25519_dalek::VerifyingKey>,
    sent_log_evicted_ids_by_pk: HashMap<[u8; 32], Vec<String>>,
    readers_hash: String,
    store: humoco_market::CardStore,
    own_coords: Option<(f64, f64)>,
    trust_by_did: HashMap<String, u8>,
    offenders: HashSet<String>,
    muted: HashSet<String>,
    active_media_blobs: Vec<(String, Vec<u8>)>,
}

type ProbeCacheEntry = (String, String, String, bool, Option<SyncRevocationNotice>);

fn is_known_offender(service: &AppService, did: &str) -> bool {
    service
        .with_wallet(|wallet| matches!(wallet.check_reputation(did), TrustStatus::KnownOffender(_)))
        .unwrap_or(false)
}

fn contact_display_label(c: &crate::models::FrontendContact) -> String {
    let first = c.profile.first_name.as_deref().unwrap_or("").trim();
    let last = c.profile.last_name.as_deref().unwrap_or("").trim();
    let full = match (first.is_empty(), last.is_empty()) {
        (false, false) => format!("{} {}", first, last),
        (false, true) => first.to_string(),
        (true, false) => last.to_string(),
        (true, true) => String::new(),
    };
    if !full.is_empty() {
        return full;
    }
    if let Some(org) = c
        .profile
        .organization
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return org.to_string();
    }
    if let Some(com) = c
        .profile
        .community
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return com.to_string();
    }
    "Unbenannter Kontakt".to_string()
}

fn collect_contact_sync_entries_from_service(
    state: &AppState,
    service: &mut AppService,
    pw: Option<&str>,
) -> Result<Vec<(FrontendSyncDescriptor, Option<u8>, String)>, FrontendError> {
    let mut contact_entries: Vec<(FrontendSyncDescriptor, Option<u8>, String)> = Vec::new();
    let mut trust_by_did: HashMap<String, Option<u8>> = HashMap::new();

    if let Ok(contacts) = state.load_contacts(service, pw) {
        for c in &contacts {
            if is_known_offender(service, &c.did) {
                continue;
            }
            if let Ok(can) = canonicalize_did(&c.did) {
                trust_by_did.insert(can, c.trust_level);
            }
            trust_by_did.insert(c.did.clone(), c.trust_level);
            let name = contact_display_label(c);
            for d in &c.syncs {
                contact_entries.push((d.clone(), c.trust_level, name.clone()));
            }
        }
    }

    let store =
        load_store_or_default(service, STORE_MARKET_CARDS, pw).map_err(FrontendError::from)?;
    for sc in store.cards.values() {
        if is_known_offender(service, &sc.card.payload.did) {
            continue;
        }
        let profile = humoco_market::extract_public_profile(&sc.card);
        let author = crate::state::format_public_profile_name(&profile)
            .unwrap_or_else(|| "Visitenkarte".to_string());
        let trust = trust_by_did
            .get(&sc.card.payload.did)
            .copied()
            .flatten()
            .or_else(|| {
                canonicalize_did(&sc.card.payload.did)
                    .ok()
                    .and_then(|c| trust_by_did.get(&c).copied().flatten())
            });
        for d in &sc.card.payload.drops {
            contact_entries.push((d.clone().into(), trust, author.clone()));
        }
    }

    Ok(contact_entries)
}

pub(crate) fn canonical_own_sync_probe_key(write_url: &str) -> String {
    let canonical =
        humoco_market::canonicalize_write_url(write_url).unwrap_or_else(|_| write_url.to_string());
    normalize_sync_url(&canonical)
}

pub async fn discover_available_syncs_impl(
    password: Option<String>,
    state: &AppState,
) -> Result<Vec<FrontendDiscoveredSync>, FrontendError> {
    let auth =
        state.authorize_session(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    let pw = auth.pw();

    let (own_sync_opt, contact_entries, security_policy, discovered_register_urls) = state
        .with_session_required(
            &auth.token,
            "Wallet session changed during sync discovery",
            |service| {
                let mut own_sync_opt: Option<FrontendSyncDescriptor> = None;
                let mut contact_entries: Vec<(FrontendSyncDescriptor, Option<u8>, String)> =
                    Vec::new();
                let now = sync_client::current_unix_timestamp();

                let own_unreachable =
                    state.read_cache_slot_for_service(service, |c| &c.own_sync_unreachable_url);
                let mark_if_own_unreachable = |desc: &mut FrontendSyncDescriptor| {
                    if desc.status == "active"
                        && own_unreachable.as_deref()
                            == Some(canonical_own_sync_probe_key(&desc.write_url).as_str())
                    {
                        desc.status = "unreachable".to_string();
                    }
                };

                if pw.is_some() || service.is_session_active() {
                    // 1. Own drop admin
                    if let Some(admin) = load_stored_sync_admin_opt(service, pw)? {
                        if !admin.descriptor.read_url.is_empty()
                            && !admin.descriptor.write_url.is_empty()
                        {
                            let mut desc: FrontendSyncDescriptor = admin.descriptor.into();
                            desc.status = "active".to_string();
                            if let Some(ref rev) = admin.revocation {
                                apply_revocation_notice(&mut desc, rev, now);
                            }
                            mark_if_own_unreachable(&mut desc);
                            own_sync_opt = Some(desc);
                        }
                    }

                    // 2. Contacts + Card store
                    contact_entries =
                        collect_contact_sync_entries_from_service(state, service, pw)?;

                    let mut policy = state
                        .get_or_load_security_policy(service, pw)
                        .map_err(FrontendError::from)?;
                    let unreachable_public = state
                        .read_caches_for_service(service, |c| {
                            c.unreachable_public_sync_urls.clone()
                        })
                        .unwrap_or_default();
                    for ps in &mut policy.public_syncs {
                        if ps.enabled
                            && !is_endpoint_revoked(&ps.status)
                            && !ps.status.trim().eq_ignore_ascii_case("pending_auth")
                            && !ps.authorized_channels.is_empty()
                            && unreachable_public
                                .contains(&canonical_own_sync_probe_key(&ps.write_url))
                        {
                            ps.status = "unreachable".to_string();
                        }
                    }
                    let sync_state: StoredSyncState =
                        load_store_or_default(service, STORE_MARKET_SYNC, pw).unwrap_or_default();
                    Ok((
                        own_sync_opt,
                        contact_entries,
                        policy,
                        sync_state.discovered_register_urls,
                    ))
                } else {
                    // timeout == 0 graceful cache fallback (no master key in RAM)
                    if let Some(Some(desc)) =
                        state.read_cache_slot_for_service(service, |c| &c.own_sync_descriptor)
                    {
                        if !desc.read_url.is_empty() && !desc.write_url.is_empty() {
                            let mut fe_desc: FrontendSyncDescriptor = desc.into();
                            fe_desc.status = "active".to_string();
                            mark_if_own_unreachable(&mut fe_desc);
                            own_sync_opt = Some(fe_desc);
                        }
                    }
                    if let Some(ab) = state.read_cache_slot_for_service(service, |c| &c.contacts) {
                        for c in ab.contacts.values() {
                            if is_known_offender(service, &c.did) {
                                continue;
                            }
                            let name = contact_display_label(c);
                            for d in &c.syncs {
                                contact_entries.push((d.clone(), c.trust_level, name.clone()));
                            }
                        }
                    }
                    let mut policy = state
                        .read_cache_slot_for_service(service, |c| &c.security_policy)
                        .unwrap_or_default();
                    let unreachable_public = state
                        .read_caches_for_service(service, |c| {
                            c.unreachable_public_sync_urls.clone()
                        })
                        .unwrap_or_default();
                    for ps in &mut policy.public_syncs {
                        if ps.enabled
                            && !is_endpoint_revoked(&ps.status)
                            && !ps.status.trim().eq_ignore_ascii_case("pending_auth")
                            && !ps.authorized_channels.is_empty()
                            && unreachable_public
                                .contains(&canonical_own_sync_probe_key(&ps.write_url))
                        {
                            ps.status = "unreachable".to_string();
                        }
                    }
                    let disc_regs = state
                        .read_cache_slot_for_service(service, |c| &c.sync_state)
                        .map(|s| s.discovered_register_urls)
                        .unwrap_or_default();
                    Ok((own_sync_opt, contact_entries, policy, disc_regs))
                }
            },
        )?;

    let quota_exceeded_urls = state.quota_exceeded_sync_urls();
    let has_custom_priority = !security_policy.sync_priority_urls.is_empty();
    let candidates =
        resolve_all_sync_candidates(&security_policy, own_sync_opt.as_ref(), &contact_entries);

    let results = candidates
        .into_iter()
        .filter(|c| {
            !(c.kind == crate::services::sync_endpoints::SyncEndpointKind::Public
                && !c.is_selected
                && is_endpoint_revoked(&c.status))
        })
        .map(|c| {
            let norm_w = normalize_sync_url(&c.descriptor.write_url);
            let reg_key = format!(
                "{}::{}",
                norm_w,
                c.descriptor.drop_pub.trim().to_ascii_lowercase()
            );
            let register_url = c
                .register_url
                .or_else(|| discovered_register_urls.get(&reg_key).cloned());
            let quota_exceeded = quota_exceeded_urls
                .contains(&canonical_own_sync_probe_key(&c.descriptor.write_url));
            FrontendDiscoveredSync {
                descriptor: c.descriptor,
                is_authorized: c.is_authorized,
                is_selected: c.is_selected || c.active_rank.is_some(),
                source_label: c.source_label,
                status: c.status,
                kind: c.kind.as_str().to_string(),
                trust_level: c.trust_level,
                is_paused: c.is_paused,
                active_rank: c.active_rank,
                has_custom_priority,
                register_url,
                access_pubkey: c.access_pubkey,
                authorized_channels: c.authorized_channels,
                additional_source_count: c.additional_source_count,
                registration_mode: c.registration_mode,
                is_starter_sync: c.is_starter_sync,
                backup_ttl_days: c.backup_ttl_days,
                quota_exceeded,
            }
        })
        .collect();

    Ok(results)
}

fn should_skip_endpoint_probe(
    ep: &FrontendSyncDescriptor,
    initial_has_healthy: bool,
    force: bool,
    now: u64,
) -> bool {
    if initial_has_healthy && !force {
        let needs_initial_probe =
            ep.status == "unverified" || ep.read_url.is_empty() || ep.drop_pub.is_empty();
        return !needs_initial_probe;
    }
    if !force {
        if let Some(last_probed) = ep.last_probed_at {
            if last_probed > now {
                return false;
            }
            let elapsed = now - last_probed;
            return match ep.status.as_str() {
                "unverified" => false,
                "pending_auth" => {
                    let min_wait = if ep.fail_count > 3 { 300 } else { 60 };
                    elapsed < min_wait
                }
                "unreachable" => {
                    let exp = ep.fail_count.min(4);
                    let backoff = (60u64 * (1u64 << exp)).min(900);
                    elapsed < backoff
                }
                "revoked" => elapsed < 3600,
                _ => elapsed < 60,
            };
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
async fn probe_single_contact_endpoint(
    state: &AppState,
    force: bool,
    client: &reqwest::Client,
    id_ctx: &SyncIdentityContext,
    ep: &mut FrontendSyncDescriptor,
    now: u64,
    probe_cache: &mut HashMap<String, ProbeCacheEntry>,
    verified_revocations: &mut Vec<(String, SyncRevocationNotice)>,
    channel_max_bytes_updates: &mut Vec<(String, String, usize)>,
    discovered_register_urls: &mut Vec<(String, String)>,
) -> bool {
    let target_url = if !ep.write_url.is_empty() {
        ep.write_url.clone()
    } else {
        ep.read_url.clone()
    };
    if target_url.is_empty() {
        return false;
    }

    let canonical_write = humoco_market::canonicalize_write_url(&target_url).unwrap_or(target_url);
    if force {
        state.clear_write_unauthorized_origin(&canonical_write);
    } else if state.is_origin_cooling_down(&canonical_write, std::time::Instant::now()) {
        return false;
    }
    let sync_endpoint_key = normalize_sync_url(&canonical_write);
    let pinned_drop_pub = canonical_drop_pub_hex(&ep.drop_pub).ok();
    let cache_key = match &pinned_drop_pub {
        Some(dp) => format!("{}::{}", sync_endpoint_key, dp),
        None => sync_endpoint_key.clone(),
    };

    if let Some((c_read, c_drop, c_status, c_ok, c_rev)) = probe_cache.get(&cache_key) {
        if *c_ok {
            ep.write_url = canonical_write;
            ep.read_url = c_read.clone();
            if ep.drop_pub.trim().is_empty()
                || ep.drop_pub.trim().eq_ignore_ascii_case(c_drop.trim())
            {
                ep.drop_pub = c_drop.clone();
            }
            let sticky_revoked = is_revocation_effective(ep, now);
            if !sticky_revoked {
                ep.status = c_status.clone();
            } else if !ep.status.eq_ignore_ascii_case("revoked") {
                ep.status = "revoked".to_string();
            }
            ep.fail_count = 0;
            ep.last_seen_at = Some(now);
            ep.last_probed_at = Some(now);
            if let Some(ref rev) = c_rev {
                apply_revocation_notice(ep, rev, now);
                verified_revocations.push((c_read.clone(), rev.clone()));
            } else {
                clear_revocation(ep, c_status, now);
            }
        } else {
            if ep.status != "revoked" && ep.status != "deprecating" {
                ep.status = c_status.clone();
            }
            ep.fail_count = ep.fail_count.saturating_add(1);
            ep.last_probed_at = Some(now);
            if let Some(ref rev) = c_rev {
                apply_revocation_notice(ep, rev, now);
                verified_revocations.push((c_read.clone(), rev.clone()));
            }
        }
        return true;
    }

    match sync_client::fetch_sync_info(client, &canonical_write).await {
        Err(e) => {
            log::warn!("Sync probe ?info failed for {}: {}", canonical_write, e);
            if e.is_local_validation() {
                return false;
            }
            state.record_origin_cooldown_for_sync_error(&canonical_write, &e);
            if e.retry_after_secs().is_some() {
                return false;
            }
            if ep.status != "revoked" && ep.status != "deprecating" {
                ep.status = "unreachable".to_string();
            }
            ep.fail_count = ep.fail_count.saturating_add(1);
            ep.last_probed_at = Some(now);
            probe_cache.insert(
                cache_key,
                (
                    ep.read_url.clone(),
                    ep.drop_pub.clone(),
                    "unreachable".to_string(),
                    false,
                    None,
                ),
            );
            true
        }
        Ok(info) => {
            let parsed_info_drop_pub = canonical_drop_pub_hex(&info.drop_pub).ok();

            if let Some(ref pinned) = pinned_drop_pub {
                if parsed_info_drop_pub.as_ref() != Some(pinned) {
                    let verified_pinned_rev = info.revocation.as_ref().and_then(|n| {
                        sync_client::verify_revocation_notice(n, pinned, &canonical_write)
                            .ok()
                            .map(|_| n.clone())
                    });
                    if let Some(ref notice) = verified_pinned_rev {
                        apply_revocation_notice(ep, notice, now);
                        ep.fail_count = 0;
                        ep.last_seen_at = Some(now);
                        ep.last_probed_at = Some(now);
                        verified_revocations.push((ep.read_url.clone(), notice.clone()));
                        probe_cache.insert(
                            cache_key,
                            (
                                ep.read_url.clone(),
                                pinned.clone(),
                                ep.status.clone(),
                                true,
                                verified_pinned_rev,
                            ),
                        );
                        return true;
                    }
                    log::warn!(
                        "Sync probe key pin mismatch for {}: pinned {}, got '{}'",
                        canonical_write,
                        pinned,
                        info.drop_pub
                    );
                    if ep.status != "revoked" && ep.status != "deprecating" {
                        ep.status = "unreachable".to_string();
                    }
                    ep.fail_count = ep.fail_count.saturating_add(1);
                    ep.last_probed_at = Some(now);
                    probe_cache.insert(
                        cache_key,
                        (
                            ep.read_url.clone(),
                            pinned.clone(),
                            "unreachable".to_string(),
                            false,
                            None,
                        ),
                    );
                    return true;
                }
            }

            let effective_drop_pub = pinned_drop_pub
                .clone()
                .or(parsed_info_drop_pub)
                .unwrap_or_default();
            if !effective_drop_pub.is_empty() {
                if let Some(ref reg_url) = info.register_url {
                    let norm_w = normalize_sync_url(&canonical_write);
                    if !norm_w.is_empty() {
                        discovered_register_urls.push((
                            format!("{}::{}", norm_w, effective_drop_pub),
                            reg_url.clone(),
                        ));
                    }
                }
            }
            let verified_rev = if !effective_drop_pub.is_empty() {
                info.revocation.as_ref().and_then(|n| {
                    sync_client::verify_revocation_notice(n, &effective_drop_pub, &canonical_write)
                        .ok()
                        .map(|_| n.clone())
                })
            } else {
                None
            };
            let trimmed_read = normalize_sync_url(&info.read_url);
            let read_url_valid = !trimmed_read.is_empty()
                && sync_client::validate_sync_read_url(&trimmed_read).is_ok();
            if !read_url_valid {
                log::warn!(
                    "Sync server at {} returned invalid read_url '{}' in ?info",
                    canonical_write,
                    info.read_url
                );
            }
            let resolved_read_url = if read_url_valid {
                trimmed_read
            } else {
                ep.read_url.clone()
            };

            ep.write_url = canonical_write.clone();
            ep.read_url = resolved_read_url.clone();
            if !effective_drop_pub.is_empty() {
                ep.drop_pub = effective_drop_pub.clone();
            }
            ep.last_seen_at = Some(now);

            let sticky_revoked = is_revocation_effective(ep, now);
            if verified_rev.is_none() {
                clear_revocation(ep, "unverified", now);
            }

            // Always derive OUR OWN stealth pubkey rather than probing a contact's foreign slot_id.
            let stealth_pk_res = if effective_drop_pub.is_empty() {
                Err(humoco_market::MarketError::Validation(
                    "Sync server ?info missing valid drop_pub".to_string(),
                ))
            } else {
                humoco_market::derive_member_stealth_pubkey(&id_ctx.my_ed_sk, &effective_drop_pub)
            };

            let probe_status: String;
            match stealth_pk_res {
                Err(e) => {
                    log::warn!(
                        "Sync probe failed to derive stealth pubkey for {} (drop_pub='{}'): {}",
                        canonical_write,
                        ep.drop_pub,
                        e
                    );
                    // Server responded to ?info (reachable), so report pending_auth rather than offline/unreachable.
                    probe_status = "pending_auth".to_string();
                    if sticky_revoked && verified_rev.is_none() {
                        ep.status = "revoked".to_string();
                    } else {
                        ep.status = "pending_auth".to_string();
                    }
                    ep.fail_count = 0;
                    ep.last_probed_at = Some(now);
                }
                Ok(stealth_pk) => {
                    let card_cap = sync_client::head_slot_capability(
                        client,
                        &canonical_write,
                        &stealth_pk,
                        "card",
                    )
                    .await;
                    if let Err(ref e) = card_cap {
                        log::warn!(
                            "Sync probe HEAD capability (card) failed on {}: {}",
                            canonical_write,
                            e
                        );
                    }
                    if let Ok(ref cap) = card_cap {
                        if let Some(mb) = cap.max_bytes.filter(|&v| v > 0) {
                            channel_max_bytes_updates.push((
                                canonical_write.clone(),
                                "card".to_string(),
                                mb,
                            ));
                        }
                    }
                    let post_cap = if card_cap.as_ref().map(|c| c.authorized).unwrap_or(false) {
                        Ok(sync_client::SyncCapabilityResult {
                            authorized: true,
                            ..Default::default()
                        })
                    } else {
                        let res = sync_client::head_slot_capability(
                            client,
                            &canonical_write,
                            &stealth_pk,
                            "post",
                        )
                        .await;
                        if let Err(ref e) = res {
                            log::warn!(
                                "Sync probe HEAD capability (post) failed on {}: {}",
                                canonical_write,
                                e
                            );
                        }
                        res
                    };

                    let is_rate_limited = card_cap
                        .as_ref()
                        .is_err_and(|e| e.retry_after_secs().is_some())
                        || post_cap
                            .as_ref()
                            .is_err_and(|e| e.retry_after_secs().is_some());
                    if is_rate_limited {
                        if let Err(ref e) = card_cap {
                            state.record_origin_cooldown_for_sync_error(&canonical_write, e);
                        }
                        if let Err(ref e) = post_cap {
                            state.record_origin_cooldown_for_sync_error(&canonical_write, e);
                        }
                        return false;
                    }

                    if card_cap.as_ref().is_ok_and(|c| c.authorized) {
                        state.clear_write_unauthorized_channel(&canonical_write, "card");
                        state.clear_write_unauthorized_channel(&canonical_write, "card_delta");
                    }
                    if post_cap.as_ref().is_ok_and(|c| c.authorized) {
                        state.clear_write_unauthorized_channel(&canonical_write, "post");
                    }
                    let is_authorized = card_cap.as_ref().map(|c| c.authorized).unwrap_or(false)
                        || post_cap.as_ref().map(|c| c.authorized).unwrap_or(false);

                    if is_authorized && read_url_valid {
                        state.clear_write_unauthorized_origin(&canonical_write);
                        probe_status = "active".to_string();
                        if sticky_revoked && verified_rev.is_none() {
                            ep.status = "revoked".to_string();
                        } else {
                            ep.status = "active".to_string();
                        }
                    } else {
                        // Server answered ?info (reachable), so never classify as offline/unreachable.
                        probe_status = "pending_auth".to_string();
                        if sticky_revoked && verified_rev.is_none() {
                            ep.status = "revoked".to_string();
                        } else {
                            ep.status = "pending_auth".to_string();
                        }
                    }
                    ep.fail_count = 0;
                    ep.last_probed_at = Some(now);
                }
            }

            if let Some(ref notice) = verified_rev {
                apply_revocation_notice(ep, notice, now);
                verified_revocations.push((resolved_read_url.clone(), notice.clone()));
            }

            probe_cache.insert(
                cache_key,
                (
                    resolved_read_url,
                    effective_drop_pub,
                    probe_status,
                    true,
                    verified_rev,
                ),
            );
            true
        }
    }
}

fn apply_probe_result_fields(target: &mut FrontendSyncDescriptor, probed: &FrontendSyncDescriptor) {
    target.write_url = probed.write_url.clone();
    target.read_url = probed.read_url.clone();
    // Preserve target.slot_id; never inherit a contact's foreign slot_id.
    if target.drop_pub.trim().is_empty()
        || target
            .drop_pub
            .trim()
            .eq_ignore_ascii_case(probed.drop_pub.trim())
    {
        target.drop_pub = probed.drop_pub.clone();
    }
    target.last_seen_at = probed.last_seen_at;
    target.last_error_at = probed.last_error_at;
    target.fail_count = probed.fail_count;
    target.status = probed.status.clone();
    target.last_probed_at = probed.last_probed_at;
    target.sunset_at = probed.sunset_at;
    target.revocation_reason = probed.revocation_reason.clone();
    target.replacement = probed.replacement.clone();
}

pub async fn probe_contact_syncs_impl(
    force: bool,
    password: Option<String>,
    state: &AppState,
) -> Result<Vec<FrontendSyncDescriptor>, FrontendError> {
    let auth =
        state.authorize_session(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    probe_contact_syncs_with_session(&auth.token, force, auth.pw(), state).await
}

pub(crate) async fn probe_contact_syncs_with_session(
    session: &crate::session::SessionToken,
    force: bool,
    password: Option<&str>,
    state: &AppState,
) -> Result<Vec<FrontendSyncDescriptor>, FrontendError> {
    let (id_ctx, initial_policy, own_sync_fe, mut probe_targets) = state.with_session_required(
        session,
        "Wallet session changed before sync probe started",
        |service| {
            let id_ctx = SyncIdentityContext::from_service(service, password)?;
            let s = state
                .get_or_load_security_policy(service, password)
                .map_err(FrontendError::from)?;
            let own_sync_fe =
                crate::services::common::load_active_own_sync_descriptor(state, service, password);
            let ab = load_store_or_default(service, STORE_ADDRESS_BOOK, password)
                .map_err(FrontendError::from)?;
            let disabled_set: HashSet<String> = s
                .disabled_sync_urls
                .iter()
                .map(|u| normalize_sync_url(u))
                .filter(|u| !u.is_empty())
                .collect();
            let mut seen_target_urls: HashSet<String> = HashSet::new();
            let mut targets: Vec<(String, String, FrontendSyncDescriptor)> = ab
                .contacts
                .into_iter()
                .flat_map(|(c_key, c)| {
                    c.syncs.into_iter().map(move |ep| {
                        let norm = normalize_sync_url(&ep.write_url);
                        (c_key.clone(), norm, ep)
                    })
                })
                .inspect(|(_, norm, _)| {
                    if !norm.is_empty() {
                        seen_target_urls.insert(norm.clone());
                    }
                })
                .collect();

            // Pre-seed seen_target_urls with already-known own/selected/active-public syncs
            // so CardStore Hop-2 discovery budget is spent only on genuinely new endpoints.
            let mut card_discovery_seen_urls = seen_target_urls.clone();
            if let Some(ref own) = own_sync_fe {
                let norm = normalize_sync_url(&own.write_url);
                if !norm.is_empty() {
                    card_discovery_seen_urls.insert(norm);
                }
            }
            for sel in &s.market_selected_syncs {
                let norm = normalize_sync_url(&sel.write_url);
                if !norm.is_empty() {
                    card_discovery_seen_urls.insert(norm);
                }
            }
            for p in &s.public_syncs {
                if !p.status.trim().eq_ignore_ascii_case("pending_auth") {
                    let norm = normalize_sync_url(&p.write_url);
                    if !norm.is_empty() {
                        card_discovery_seen_urls.insert(norm);
                    }
                }
            }

            // P1: Collect organic discovery candidates from validated Hop-2 cards in CardStore (max 8 per run).
            if let Ok(Some(card_store)) = crate::state::load_store_opt::<humoco_market::CardStore>(
                service,
                STORE_MARKET_CARDS,
                password,
            ) {
                let sync_state: StoredSyncState =
                    load_store_or_default(service, crate::state::STORE_MARKET_SYNC, password)
                        .unwrap_or_default();
                let now_check = sync_client::current_unix_timestamp();
                const MAX_CARD_STORE_DISCOVERY_PROBES: usize = 8;
                let mut added_discovery = 0usize;
                'cards: for sc in card_store.cards.values() {
                    for mut ep in sanitize_untrusted_sync_descriptors(
                        &sc.card.payload.drops,
                        humoco_market::MAX_CARD_DROPS,
                    ) {
                        ep.status = "unverified".to_string();
                        let norm = normalize_sync_url(&ep.write_url);
                        let disc_key =
                            format!("{}::{}", norm, ep.drop_pub.trim().to_ascii_lowercase());
                        let cooling_down = !force
                            && sync_state
                                .discovery_probe_last_at
                                .get(&disc_key)
                                .is_some_and(|&ts| {
                                    now_check.saturating_sub(ts) < DISCOVERY_PROBE_COOLDOWN_SECS
                                });
                        if norm.is_empty()
                            || cooling_down
                            || is_endpoint_revoked(&ep.status)
                            || crate::services::sync_endpoints::is_url_in_disabled_set(
                                &disabled_set,
                                &ep,
                            )
                            || !card_discovery_seen_urls.insert(norm.clone())
                        {
                            continue;
                        }
                        // Sentinel empty contact_key keeps address_book clean while allowing full auto-activation
                        targets.push((String::new(), norm, ep));
                        added_discovery += 1;
                        if added_discovery >= MAX_CARD_STORE_DISCOVERY_PROBES {
                            break 'cards;
                        }
                    }
                }
            }
            Ok((id_ctx, s, own_sync_fe, targets))
        },
    )?;

    let healthy_count = resolve_all_sync_candidates(&initial_policy, own_sync_fe.as_ref(), &[])
        .into_iter()
        .filter(|c| {
            c.kind != crate::services::sync_endpoints::SyncEndpointKind::Public
                && !c.is_paused
                && c.is_authorized
                && !is_endpoint_revoked(&c.status)
                && c.descriptor.fail_count == 0
        })
        .count();
    let has_full_redundancy = healthy_count >= humoco_market::MAX_CARD_DROPS;

    let now = sync_client::current_unix_timestamp();
    let client = sync_client::create_sync_probe_client();
    let mut probed_updates: Vec<(String, String, FrontendSyncDescriptor)> = Vec::new();
    let mut probed_endpoints: Vec<FrontendSyncDescriptor> = Vec::new();
    let mut probe_cache: HashMap<String, ProbeCacheEntry> = HashMap::new();
    let mut verified_revocations: Vec<(String, SyncRevocationNotice)> = Vec::new();
    let mut channel_max_bytes_updates: Vec<(String, String, usize)> = Vec::new();
    let mut discovered_register_urls: Vec<(String, String)> = Vec::new();
    let mut discovery_probed_keys: Vec<String> = Vec::new();

    let should_probe_own = force
        || state
            .with_session(session, |service| {
                Ok(state
                    .read_cache_slot_for_service(service, |c| &c.own_sync_unreachable_url)
                    .is_some())
            })
            .ok()
            .flatten()
            .unwrap_or(false);

    if should_probe_own {
        if let Some(ref own) = own_sync_fe {
            let target_url = humoco_market::canonicalize_write_url(&own.write_url)
                .unwrap_or_else(|_| own.write_url.clone());
            if force {
                state.clear_write_unauthorized_origin(&target_url);
            }
            let own_norm = canonical_own_sync_probe_key(&own.write_url);
            if !own_norm.is_empty()
                && (force
                    || !state.is_origin_cooling_down(&target_url, std::time::Instant::now()))
            {
                let pinned_drop_pub = canonical_drop_pub_hex(&own.drop_pub).ok();
                let own_unreachable = match sync_client::fetch_sync_info(&client, &target_url).await
                {
                    Ok(info) => {
                        let pin_matches = pinned_drop_pub.as_ref().is_none_or(|pinned| {
                            canonical_drop_pub_hex(&info.drop_pub).ok().as_ref() == Some(pinned)
                        });
                        if pin_matches {
                            None
                        } else {
                            Some(own_norm)
                        }
                    }
                    Err(e) if e.retry_after_secs().is_some() => {
                        state.record_origin_cooldown_for_sync_error(&target_url, &e);
                        None
                    }
                    Err(e) if !e.is_local_validation() => Some(own_norm),
                    Err(_) => None,
                };
                if state.is_generation_current(session.generation) {
                    let _ = state.with_session(session, |service| {
                        state.write_cache_slot_for_service(
                            service,
                            |c| &mut c.own_sync_unreachable_url,
                            own_unreachable,
                        );
                        Ok(())
                    });
                }
            }
        } else if state.is_generation_current(session.generation) {
            let _ = state.with_session(session, |service| {
                state.write_cache_slot_for_service(
                    service,
                    |c| &mut c.own_sync_unreachable_url,
                    None,
                );
                Ok(())
            });
        }
    }

    let prev_unreachable_public: HashSet<String> = state
        .with_session(session, |service| {
            Ok(state
                .read_caches_for_service(service, |c| c.unreachable_public_sync_urls.clone())
                .unwrap_or_default())
        })
        .ok()
        .flatten()
        .unwrap_or_default();
    let should_probe_public = force || !prev_unreachable_public.is_empty();
    if should_probe_public {
        let disabled_set: HashSet<String> = initial_policy
            .disabled_sync_urls
            .iter()
            .map(|u| normalize_sync_url(u))
            .filter(|u| !u.is_empty())
            .collect();
        let mut public_probe_updates: Vec<(String, bool)> = Vec::new();
        for ps in &initial_policy.public_syncs {
            if !ps.enabled
                || is_endpoint_revoked(&ps.status)
                || ps.status.trim().eq_ignore_ascii_case("pending_auth")
                || ps.authorized_channels.is_empty()
            {
                continue;
            }
            let nw = normalize_sync_url(&ps.write_url);
            let nr = normalize_sync_url(&ps.read_url);
            if (!nw.is_empty() && disabled_set.contains(&nw))
                || (!nr.is_empty() && disabled_set.contains(&nr))
            {
                continue;
            }
            let pub_key = canonical_own_sync_probe_key(&ps.write_url);
            if pub_key.is_empty() {
                continue;
            }
            let target_url = humoco_market::canonicalize_write_url(&ps.write_url)
                .unwrap_or_else(|_| ps.write_url.clone());
            if force {
                state.clear_write_unauthorized_origin(&target_url);
            } else if state.is_origin_cooling_down(&target_url, std::time::Instant::now()) {
                let was_unreachable = prev_unreachable_public.contains(&pub_key);
                public_probe_updates.push((pub_key, was_unreachable));
                continue;
            }
            let pinned_drop_pub = canonical_drop_pub_hex(&ps.drop_pub).ok();
            let is_unreachable = match sync_client::fetch_sync_info(&client, &target_url).await {
                Ok(info) => pinned_drop_pub.as_ref().is_some_and(|pinned| {
                    canonical_drop_pub_hex(&info.drop_pub).ok().as_ref() != Some(pinned)
                }),
                Err(e) if e.retry_after_secs().is_some() => {
                    state.record_origin_cooldown_for_sync_error(&target_url, &e);
                    false
                }
                Err(e) if !e.is_local_validation() => true,
                Err(_) => false,
            };
            public_probe_updates.push((pub_key, is_unreachable));
        }
        if state.is_generation_current(session.generation) {
            let _ = state.with_session(session, |service| {
                let current_policy = state
                    .get_or_load_security_policy(service, password)
                    .ok()
                    .or_else(|| state.read_cache_slot_for_service(service, |c| &c.security_policy));
                state.update_public_sync_reachability(
                    service,
                    &public_probe_updates,
                    current_policy.as_ref(),
                );
                Ok(())
            });
        }
    }

    for (contact_key, orig_norm_write, ep) in &mut probe_targets {
        if !state.is_generation_current(session.generation) {
            return Ok(Vec::new());
        }
        if should_skip_endpoint_probe(ep, has_full_redundancy, force, now) {
            continue;
        }

        if probe_single_contact_endpoint(
            state,
            force,
            &client,
            &id_ctx,
            ep,
            now,
            &mut probe_cache,
            &mut verified_revocations,
            &mut channel_max_bytes_updates,
            &mut discovered_register_urls,
        )
        .await
        {
            if contact_key.is_empty() && !orig_norm_write.is_empty() {
                discovery_probed_keys.push(format!(
                    "{}::{}",
                    orig_norm_write,
                    ep.drop_pub.trim().to_ascii_lowercase()
                ));
            }
            probed_updates.push((contact_key.clone(), orig_norm_write.clone(), ep.clone()));
            probed_endpoints.push(ep.clone());
        }
    }

    let final_book_opt = state.with_session(session, |service| {
        let mut fresh_ab = load_store_or_default(service, STORE_ADDRESS_BOOK, password)
            .map_err(FrontendError::from)?;
        let mut contacts_modified = false;

        for (contact_key, orig_norm_write, probed_ep) in &probed_updates {
            if let Some(contact) = fresh_ab.contacts.get_mut(contact_key) {
                if let Some(ep) = contact.syncs.iter_mut().find(|existing| {
                    normalize_sync_url(&existing.write_url) == *orig_norm_write
                        && (existing.drop_pub.trim().is_empty()
                            || probed_ep.drop_pub.trim().is_empty()
                            || existing
                                .drop_pub
                                .trim()
                                .eq_ignore_ascii_case(probed_ep.drop_pub.trim()))
                }) {
                    apply_probe_result_fields(ep, probed_ep);
                    contacts_modified = true;
                }
            }
        }

        for (rev_read_url, notice) in &verified_revocations {
            if apply_revocation_notice_to_address_book(&mut fresh_ab, rev_read_url, notice, now) {
                contacts_modified = true;
            }
        }

        if contacts_modified {
            save_store(service, STORE_ADDRESS_BOOK, &fresh_ab, password)
                .map_err(FrontendError::from)?;
            state.set_cached_contacts_for_service(service, Some(fresh_ab.clone()));
        }
        Ok(fresh_ab)
    })?;

    let Some(ref final_book) = final_book_opt else {
        return Ok(Vec::new());
    };

    if !probed_endpoints.is_empty() {
        let fresh_own_sync_fe = final_book_opt
            .as_ref()
            .and_then(|_| {
                state
                    .with_session(session, |service| {
                        Ok(crate::services::common::load_active_own_sync_descriptor(
                            state, service, password,
                        ))
                    })
                    .ok()
                    .flatten()
                    .flatten()
            })
            .or(own_sync_fe);
        let own_write_norm = fresh_own_sync_fe
            .as_ref()
            .map(|d| normalize_sync_url(&d.write_url));
        let trust_by_norm_write: HashMap<String, u8> = final_book_opt
            .as_ref()
            .map(|book| {
                let mut map = HashMap::new();
                for c in book.contacts.values() {
                    if let Some(tl) = c.trust_level {
                        for d in &c.syncs {
                            let nw = normalize_sync_url(&d.write_url);
                            if !nw.is_empty() {
                                map.entry(nw)
                                    .and_modify(|e: &mut u8| *e = (*e).max(tl))
                                    .or_insert(tl);
                            }
                        }
                    }
                }
                map
            })
            .unwrap_or_default();

        let mut top3_changed = false;
        let mut unlocked_first_sync = false;
        let mut displaced_public_syncs: Vec<crate::settings::StoredPublicSync> = Vec::new();
        let updated_policy =
            state.mutate_security_policy_for_session(session, password, |policy| {
                let before_top3 = resolve_active_prioritized_sync_descriptors(
                    policy,
                    fresh_own_sync_fe.as_ref(),
                    &[],
                    None,
                    Some(humoco_market::MAX_CARD_DROPS),
                );
                let before_top3_norm_writes: HashSet<String> = before_top3
                    .iter()
                    .map(|d| normalize_sync_url(&d.write_url))
                    .filter(|u| !u.is_empty())
                    .collect();
                let mut modified = false;
                for ep in &probed_endpoints {
                    for sel in &mut policy.market_selected_syncs {
                        if descriptors_compatible_for_policy(sel, ep) {
                            apply_probe_result_fields(sel, ep);
                            modified = true;
                        }
                    }
                }

                // Only non-pending public syncs (active/revoked/deprecating) block stealth auto-activation;
                // a pending_auth private entry at the same URL gets promoted once stealth auth succeeds.
                let blocking_public_norm_urls: HashSet<String> = policy
                    .public_syncs
                    .iter()
                    .filter(|p| !p.status.trim().eq_ignore_ascii_case("pending_auth"))
                    .map(|p| normalize_sync_url(&p.write_url))
                    .filter(|u| !u.is_empty())
                    .collect();
                let disabled_set: HashSet<String> = policy
                    .disabled_sync_urls
                    .iter()
                    .map(|u| normalize_sync_url(u))
                    .filter(|u| !u.is_empty())
                    .collect();

                for ep in &probed_endpoints {
                    let norm_ep = sync_endpoint_key(ep);
                    let is_healthy = (ep.status == "active" || ep.status == "deprecating")
                        && !ep.read_url.is_empty()
                        && !ep.drop_pub.is_empty();
                    if !is_healthy || norm_ep.is_empty() {
                        continue;
                    }
                    if own_write_norm.as_deref() == Some(norm_ep.as_str())
                        || blocking_public_norm_urls.contains(&norm_ep)
                        || crate::services::sync_endpoints::is_url_in_disabled_set(
                            &disabled_set,
                            ep,
                        )
                    {
                        continue;
                    }
                    let public_pin_mismatch = policy.public_syncs.iter().any(|p| {
                        crate::services::sync_endpoints::endpoints_overlap(
                            &p.read_url,
                            &p.write_url,
                            &ep.read_url,
                            &ep.write_url,
                        ) && !p.drop_pub.trim().is_empty()
                            && !crate::services::sync_endpoints::drop_pub_matches(
                                &p.drop_pub,
                                &ep.drop_pub,
                            )
                    });
                    if public_pin_mismatch {
                        continue;
                    }
                    let overlapping_selected = policy
                        .market_selected_syncs
                        .iter()
                        .find(|s| descriptors_overlap(s, ep));
                    if let Some(existing_sel) = overlapping_selected {
                        if descriptors_compatible_for_policy(existing_sel, ep) {
                            let before_pub = policy.public_syncs.len();
                            policy.public_syncs.retain(|p| {
                                !(p.status.trim().eq_ignore_ascii_case("pending_auth")
                                    && crate::services::sync_endpoints::endpoints_overlap(
                                        &p.read_url,
                                        &p.write_url,
                                        &ep.read_url,
                                        &ep.write_url,
                                    ))
                            });
                            if policy.public_syncs.len() != before_pub {
                                modified = true;
                            }
                        }
                        // Reject key-pin mismatch (different pinned drop_pub at same URL)
                        continue;
                    }
                    let new_entry = FrontendSyncDescriptor {
                        write_url: ep.write_url.clone(),
                        read_url: ep.read_url.clone(),
                        slot_id: None,
                        drop_pub: ep.drop_pub.clone(),
                        last_seen_at: ep.last_seen_at,
                        last_error_at: None,
                        fail_count: 0,
                        status: ep.status.clone(),
                        last_probed_at: Some(now),
                        sunset_at: ep.sunset_at,
                        revocation_reason: ep.revocation_reason.clone(),
                        replacement: ep.replacement.clone(),
                    };
                    let mut promoted = false;
                    if policy.market_selected_syncs.len() < humoco_market::MAX_CARD_DROPS {
                        policy.market_selected_syncs.push(new_entry);
                        modified = true;
                        promoted = true;
                    } else if let Some(rev_idx) = policy
                        .market_selected_syncs
                        .iter()
                        .position(|s| is_endpoint_revoked(&s.status))
                    {
                        policy.market_selected_syncs[rev_idx] = new_entry;
                        modified = true;
                        promoted = true;
                    } else if policy.sync_priority_urls.is_empty() {
                        let new_trust = trust_by_norm_write.get(&norm_ep).copied().unwrap_or(0);
                        let worst =
                            policy
                                .market_selected_syncs
                                .iter()
                                .enumerate()
                                .min_by_key(|(_, s)| {
                                    let t = trust_by_norm_write
                                        .get(&normalize_sync_url(&s.write_url))
                                        .copied()
                                        .unwrap_or(0);
                                    let paused =
                                        crate::services::sync_endpoints::is_url_in_disabled_set(
                                            &disabled_set,
                                            s,
                                        );
                                    (!paused, t, s.last_seen_at.unwrap_or(0))
                                });
                        if let Some((worst_idx, worst_ep)) = worst {
                            let worst_trust = trust_by_norm_write
                                .get(&normalize_sync_url(&worst_ep.write_url))
                                .copied()
                                .unwrap_or(0);
                            let worst_paused =
                                crate::services::sync_endpoints::is_url_in_disabled_set(
                                    &disabled_set,
                                    worst_ep,
                                );
                            if worst_paused || new_trust > worst_trust {
                                policy.market_selected_syncs[worst_idx] = new_entry;
                                modified = true;
                                promoted = true;
                            }
                        }
                    }
                    if promoted {
                        policy.public_syncs.retain(|p| {
                            !(p.status.trim().eq_ignore_ascii_case("pending_auth")
                                && crate::services::sync_endpoints::endpoints_overlap(
                                    &p.read_url,
                                    &p.write_url,
                                    &ep.read_url,
                                    &ep.write_url,
                                ))
                        });
                    }
                }

                // Keep market_selected_syncs ordered in canonical WoT/custom priority order when modified
                if modified && policy.market_selected_syncs.len() > 1 {
                    let priority_urls = &policy.sync_priority_urls;
                    policy.market_selected_syncs.sort_by(|a, b| {
                        let na = normalize_sync_url(&a.write_url);
                        let nb = normalize_sync_url(&b.write_url);
                        let ca = priority_urls
                            .iter()
                            .position(|u| normalize_sync_url(u) == na);
                        let cb = priority_urls
                            .iter()
                            .position(|u| normalize_sync_url(u) == nb);
                        match (ca, cb) {
                            (Some(pa), Some(pb)) => return pa.cmp(&pb),
                            (Some(_), None) => return std::cmp::Ordering::Less,
                            (None, Some(_)) => return std::cmp::Ordering::Greater,
                            (None, None) => {}
                        }
                        let rev_a = is_endpoint_revoked(&a.status);
                        let rev_b = is_endpoint_revoked(&b.status);
                        rev_a
                            .cmp(&rev_b)
                            .then_with(|| {
                                let ta = trust_by_norm_write.get(&na).copied().unwrap_or(0);
                                let tb = trust_by_norm_write.get(&nb).copied().unwrap_or(0);
                                tb.cmp(&ta)
                            })
                            .then_with(|| {
                                b.last_seen_at
                                    .unwrap_or(0)
                                    .cmp(&a.last_seen_at.unwrap_or(0))
                            })
                    });
                }

                if modified {
                    let after_top3 = resolve_active_prioritized_sync_descriptors(
                        policy,
                        fresh_own_sync_fe.as_ref(),
                        &[],
                        None,
                        Some(humoco_market::MAX_CARD_DROPS),
                    );
                    let route_sig =
                        |list: &[FrontendSyncDescriptor]| -> Vec<(String, String, String, bool)> {
                            list.iter()
                                .map(|d| {
                                    (
                                        normalize_sync_url(&d.write_url),
                                        normalize_sync_url(&d.read_url),
                                        d.drop_pub.trim().to_ascii_lowercase(),
                                        is_endpoint_revoked(&d.status),
                                    )
                                })
                                .collect()
                        };
                    top3_changed = route_sig(&before_top3) != route_sig(&after_top3);
                    unlocked_first_sync = before_top3.is_empty() && !after_top3.is_empty();
                    let after_top3_norm_writes: HashSet<String> = after_top3
                        .iter()
                        .map(|d| normalize_sync_url(&d.write_url))
                        .filter(|u| !u.is_empty())
                        .collect();
                    displaced_public_syncs = policy
                        .public_syncs
                        .iter()
                        .filter(|ps| {
                            let nw = normalize_sync_url(&ps.write_url);
                            ps.enabled
                                && !is_endpoint_revoked(&ps.status)
                                && !ps.status.trim().eq_ignore_ascii_case("pending_auth")
                                && (ps.authorized_channels.is_empty()
                                    || ps.authorized_channels.iter().any(|c| c == "card"))
                                && !nw.is_empty()
                                && before_top3_norm_writes.contains(&nw)
                                && !after_top3_norm_writes.contains(&nw)
                        })
                        .cloned()
                        .collect();
                }
                modified
            })?;
        if top3_changed {
            if let Some(policy) = updated_policy {
                let farewell_blob_opt = state
                    .with_session(session, |service| {
                        sync_own_card_drops_on_settings_change(
                            state,
                            service,
                            &policy.market_selected_syncs,
                            password,
                        );
                        if !displaced_public_syncs.is_empty() {
                            Ok(prepare_own_farewell_card_blob(
                                state, service, &id_ctx, password,
                            ))
                        } else {
                            Ok(None)
                        }
                    })
                    .ok()
                    .flatten();
                if let Some(farewell_blob) = farewell_blob_opt.flatten() {
                    upload_farewell_card_to_displaced_publics(
                        &client,
                        &id_ctx,
                        &displaced_public_syncs,
                        &farewell_blob,
                        now,
                    )
                    .await;
                }
                let _ =
                    enqueue_guardian_locator_updates_if_configured(state, session, password).await;
                state.wake_sync_coordinator(crate::state::SyncWakeRequest {
                    market: unlocked_first_sync,
                    post: unlocked_first_sync,
                    sync_backup: true,
                    ..Default::default()
                });
            }
        }
    }

    save_channel_max_bytes_updates(state, session, password, &channel_max_bytes_updates);
    persist_discovery_probe_metadata(
        state,
        session,
        password,
        &discovery_probed_keys,
        &discovered_register_urls,
        now,
    );

    let mut all_syncs = Vec::new();
    for c in final_book.contacts.values() {
        all_syncs.extend(c.syncs.clone());
    }
    Ok(all_syncs)
}

fn prepare_own_farewell_card_blob(
    state: &AppState,
    service: &mut AppService,
    id_ctx: &SyncIdentityContext,
    password: Option<&str>,
) -> Option<Vec<u8>> {
    let ui_prefs = state.get_or_load_ui_preferences(service, password).ok()?;
    if !ui_prefs.market_sync_enabled {
        return None;
    }
    let own_profile = crate::state::load_store_opt::<StoredOwnMarketProfile>(
        service,
        crate::state::STORE_OWN_MARKET_PROFILE,
        password,
    )
    .ok()??;
    if !own_profile.published {
        return None;
    }
    let own_card = own_profile.last_card?;
    let reg = state.get_or_load_wot_register(service, password).ok()?;
    let mut readers_by_pk: HashMap<[u8; 32], (u8, ed25519_dalek::VerifyingKey)> = HashMap::new();
    for (did, entry) in &reg.own_contacts {
        if entry.level >= ui_prefs.share_min_level && !is_known_offender(service, did) {
            if let Ok(pk) = human_money_core::crypto::get_pubkey_from_user_id(did) {
                readers_by_pk
                    .entry(*pk.as_bytes())
                    .and_modify(|(lvl, _)| *lvl = (*lvl).max(entry.level))
                    .or_insert((entry.level, pk));
            }
        }
    }
    let mut prioritized: Vec<(u8, ed25519_dalek::VerifyingKey)> =
        readers_by_pk.into_values().collect();
    prioritized.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.as_bytes().cmp(b.1.as_bytes()))
    });
    prioritized.truncate(humoco_market::MAX_SLOT_RECIPIENTS);
    let readers: Vec<ed25519_dalek::VerifyingKey> =
        prioritized.into_iter().map(|(_, pk)| pk).collect();
    if readers.is_empty() {
        return None;
    }
    let now_secs = sync_client::current_unix_timestamp();
    let own_wire = humoco_market::render_wire(&own_card, 1, humoco_market::WireFilter::Full)?;
    let bundle = humoco_market::build_card_bundle(
        Some(own_wire.as_str()),
        &[],
        None,
        now_secs,
        &|_| 0,
        readers.len(),
        SYNC_CARD_MAX_BYTES,
        &id_ctx.my_did,
        &id_ctx.my_ed_sk,
    )
    .ok()?;
    humoco_market::seal_slot_blob(&bundle, &readers, SYNC_CARD_MAX_BYTES).ok()
}

async fn upload_farewell_card_to_displaced_publics(
    client: &reqwest::Client,
    id_ctx: &SyncIdentityContext,
    displaced_public_syncs: &[crate::settings::StoredPublicSync],
    farewell_blob: &[u8],
    now_secs: u64,
) {
    for ps in displaced_public_syncs {
        let drop_desc = humoco_market::DropDescriptor {
            write_url: ps.write_url.clone(),
            read_url: ps.read_url.clone(),
            slot_id: (!ps.access_pubkey.trim().is_empty()).then(|| ps.access_pubkey.clone()),
            drop_pub: ps.drop_pub.clone(),
        };
        let signer = DropChannelSigner::from_identity(id_ctx, &drop_desc);
        if let Ok(signed) = signer.sign_request(
            "PUT",
            "card",
            now_secs,
            &sync_client::generate_sync_nonce(),
            farewell_blob,
        ) {
            let _ =
                sync_client::put_slot(client, &ps.write_url, &signed, "card", farewell_blob, None)
                    .await;
        }
    }
}

fn persist_discovery_probe_metadata(
    state: &AppState,
    session: &SessionToken,
    password: Option<&str>,
    probed_keys: &[String],
    discovered_reg_urls: &[(String, String)],
    now_secs: u64,
) {
    if probed_keys.is_empty() && discovered_reg_urls.is_empty() {
        return;
    }
    let _ = state.with_session(session, |service| {
        let mut sync_state: StoredSyncState =
            load_store_or_default(service, crate::state::STORE_MARKET_SYNC, password)
                .map_err(FrontendError::from)?;
        let mut changed = false;
        let before_probes = sync_state.discovery_probe_last_at.len();
        sync_state
            .discovery_probe_last_at
            .retain(|_, ts| now_secs.saturating_sub(*ts) < 86_400);
        if sync_state.discovery_probe_last_at.len() != before_probes {
            changed = true;
        }
        for key in probed_keys {
            if !key.is_empty() {
                sync_state
                    .discovery_probe_last_at
                    .insert(key.clone(), now_secs);
                changed = true;
            }
        }
        if sync_state.discovery_probe_last_at.len() > 512 {
            let mut entries: Vec<(String, u64)> = sync_state
                .discovery_probe_last_at
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            entries.sort_by_key(|(_, ts)| *ts);
            let remove_n = entries.len().saturating_sub(512);
            for (k, _) in entries.into_iter().take(remove_n) {
                sync_state.discovery_probe_last_at.remove(&k);
            }
        }
        for (key, reg_url) in discovered_reg_urls {
            if !key.is_empty()
                && !reg_url.trim().is_empty()
                && sync_state.discovered_register_urls.get(key) != Some(reg_url)
            {
                sync_state
                    .discovered_register_urls
                    .insert(key.clone(), reg_url.clone());
                changed = true;
            }
        }
        if sync_state.discovered_register_urls.len() > 512 {
            let mut keys: Vec<String> = sync_state
                .discovered_register_urls
                .keys()
                .cloned()
                .collect();
            keys.sort();
            let remove_n = keys.len().saturating_sub(512);
            for k in keys.into_iter().take(remove_n) {
                sync_state.discovered_register_urls.remove(&k);
            }
        }
        if changed {
            let mut batch = ProfileBatchCommit::new();
            batch.sync_state(sync_state);
            batch
                .commit(state, service, password)
                .map_err(FrontendError::from)?;
        }
        Ok(())
    });
}

pub async fn set_selected_upload_syncs_impl(
    syncs: Vec<FrontendSyncDescriptor>,
    password: Option<String>,
    state: &AppState,
) -> Result<Vec<FrontendSyncDescriptor>, FrontendError> {
    set_selected_upload_syncs_with_options_impl(syncs, None, None, password, state).await
}

pub async fn set_selected_upload_syncs_with_options_impl(
    syncs: Vec<FrontendSyncDescriptor>,
    priority_urls: Option<Vec<String>>,
    disabled_urls: Option<Vec<String>>,
    password: Option<String>,
    state: &AppState,
) -> Result<Vec<FrontendSyncDescriptor>, FrontendError> {
    let auth = state.authorize_session(crate::state::RequiredAccess::Full, password.as_deref())?;
    if syncs.len() > 3 {
        return Err(FrontendError::from(
            "Maximum 3 upload drops allowed".to_string(),
        ));
    }

    for d in &syncs {
        validate_upload_sync_descriptor(d)?;
    }

    let saved_syncs = {
        // Serialize SecurityPolicy + OwnMarketProfile RMW under market_op_lock, and drop it before
        // enqueue_guardian_locator_updates_if_configured (which acquires recovery_op_lock -> post_op_lock).
        let _market_guard = state.market_op_lock.lock().await;
        state.with_session_required(
            &auth.token,
            "Active wallet session changed before upload syncs could be saved",
            |service| {
                let mut policy = state
                    .get_or_load_security_policy(service, auth.pw())
                    .map_err(FrontendError::from)?;
                policy.market_selected_syncs = syncs.clone();

                if let Some(ref raw_prio) = priority_urls {
                    let mut deduped_prio = Vec::new();
                    let mut seen_prio = HashSet::new();
                    for u in raw_prio {
                        let norm = normalize_sync_url(u);
                        if !norm.is_empty() && seen_prio.insert(norm.clone()) {
                            deduped_prio.push(norm);
                        }
                    }
                    policy.sync_priority_urls = deduped_prio;
                }

                let mut resumed_public_clears: Vec<(String, bool)> = Vec::new();
                if let Some(ref raw_disabled) = disabled_urls {
                    let prev_disabled_set: std::collections::BTreeSet<String> = policy
                        .disabled_sync_urls
                        .iter()
                        .map(|u| normalize_sync_url(u))
                        .filter(|u| !u.is_empty())
                        .collect();
                    let disabled_set: std::collections::BTreeSet<String> = raw_disabled
                        .iter()
                        .map(|u| normalize_sync_url(u))
                        .filter(|u| !u.is_empty())
                        .collect();
                    policy.disabled_sync_urls = disabled_set.clone();

                    for pd in &mut policy.public_syncs {
                        let is_rev = is_endpoint_revoked(&pd.status);
                        let is_pending = pd.status.eq_ignore_ascii_case("pending_auth")
                            || (pd.authorized_channels.is_empty()
                                && !pd.enabled
                                && !is_rev
                                && !pd.status.eq_ignore_ascii_case("active"));
                        if !is_rev && !is_pending {
                            let nw = normalize_sync_url(&pd.write_url);
                            let nr = normalize_sync_url(&pd.read_url);
                            let was_paused = !pd.enabled
                                || (!nw.is_empty() && prev_disabled_set.contains(&nw))
                                || (!nr.is_empty() && prev_disabled_set.contains(&nr));
                            let paused = (!nw.is_empty() && disabled_set.contains(&nw))
                                || (!nr.is_empty() && disabled_set.contains(&nr));
                            pd.enabled = !paused;
                            if was_paused && !paused && !pd.write_url.is_empty() {
                                resumed_public_clears.push((pd.write_url.clone(), false));
                            }
                        }
                    }
                }

                if priority_urls.is_some() || disabled_urls.is_some() {
                    let own_sync_fe = crate::services::common::load_active_own_sync_descriptor(
                        state,
                        service,
                        auth.pw(),
                    );
                    let mut contact_entries =
                        collect_contact_sync_entries_from_service(state, service, auth.pw())?;
                    for d in &syncs {
                        contact_entries.push((d.clone(), None, String::new()));
                    }
                    let candidates = resolve_all_sync_candidates(
                        &policy,
                        own_sync_fe.as_ref(),
                        &contact_entries,
                    );
                    let mut rebuilt: Vec<FrontendSyncDescriptor> = Vec::new();
                    let mut picked_indices = HashSet::new();
                    // Pass 1: healthy authorized Contact candidates
                    for (idx, c) in candidates.iter().enumerate() {
                        if rebuilt.len() >= humoco_market::MAX_CARD_DROPS {
                            break;
                        }
                        if c.kind == crate::services::sync_endpoints::SyncEndpointKind::Contact
                            && !c.is_paused
                            && !is_endpoint_revoked(&c.status)
                            && c.is_authorized
                        {
                            rebuilt.push(c.descriptor.clone());
                            picked_indices.insert(idx);
                        }
                    }
                    // Pass 2 (Anti-Flapping): fill remaining capacity with already-selected Contact slots
                    if rebuilt.len() < humoco_market::MAX_CARD_DROPS {
                        for (idx, c) in candidates.iter().enumerate() {
                            if rebuilt.len() >= humoco_market::MAX_CARD_DROPS {
                                break;
                            }
                            if !picked_indices.contains(&idx)
                                && c.kind
                                    == crate::services::sync_endpoints::SyncEndpointKind::Contact
                                && !c.is_paused
                                && !is_endpoint_revoked(&c.status)
                                && c.is_selected
                                && !c.status.eq_ignore_ascii_case("pending_auth")
                            {
                                rebuilt.push(c.descriptor.clone());
                            }
                        }
                    }
                    policy.market_selected_syncs = rebuilt;
                }

                let updated_profile = super::admin::build_resigned_own_card_profile_for_policy(
                    state,
                    service,
                    &policy,
                    auth.pw(),
                );
                let result_syncs = policy.market_selected_syncs.clone();

                let policy_for_reachability = policy.clone();
                let mut batch = ProfileBatchCommit::new();
                batch.security_policy(policy);
                if let Some(prof) = updated_profile {
                    batch.own_market_profile(prof);
                }
                batch
                    .commit(state, service, auth.pw())
                    .map_err(FrontendError::from)?;
                if disabled_urls.is_some() {
                    state.update_public_sync_reachability(
                        service,
                        &resumed_public_clears,
                        Some(&policy_for_reachability),
                    );
                }
                Ok(result_syncs)
            },
        )?
    };

    if state.is_generation_current(auth.generation()) {
        let _ = enqueue_guardian_locator_updates_if_configured(state, &auth.token, auth.pw()).await;
    }

    // Trigger upload to selected drops and wake backup sync.
    if state.is_generation_current(auth.generation()) {
        state.wake_sync_coordinator(crate::state::SyncWakeRequest {
            sync_backup: true,
            ..Default::default()
        });
        let _ = super::sync_market_channels_impl(
            None,
            Some(true),
            auth.pw().map(str::to_string),
            state,
        )
        .await;
    }

    Ok(saved_syncs)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn import_decrypted_card_bundle(
    bundle: humoco_market::CardBundle,
    read_url: &str,
    now_secs: u64,
    max_stored_cards: usize,
    service: &AppService,
    store: &mut humoco_market::CardStore,
    sync_state: &mut StoredSyncState,
    address_book: &mut FrontendAddressBook,
    contacts_changed: &mut bool,
) -> (usize, usize, usize) {
    if let Err(e) = humoco_market::verify_card_bundle(&bundle) {
        log::warn!(
            "Rejected decrypted CardBundle from {} with invalid writer signature: {}",
            read_url,
            e
        );
        return (0, 0, 0);
    }

    let own_pk_bytes = service
        .with_wallet_and_identity(|_, id| *id.public_key.as_bytes())
        .ok();
    let mut count = 0;
    let mut applied_tombstones = 0;
    let mut new_ads = 0;
    let mut before_ads_by_did: HashMap<String, HashSet<String>> = HashMap::new();
    for sc in store.cards.values() {
        let ids: HashSet<String> = humoco_market::sd_card::active_ads(&sc.card, now_secs)
            .into_iter()
            .map(|a| a.id)
            .collect();
        before_ads_by_did.insert(sc.card.payload.did.clone(), ids);
    }

    for env in &bundle.envelopes {
        if let Some(my_pk) = own_pk_bytes {
            if let Ok(card) = humoco_market::verify_sd_card(&env.card_wire) {
                if human_money_core::crypto::get_pubkey_from_user_id(&card.payload.did)
                    .ok()
                    .map(|pk| *pk.as_bytes())
                    == Some(my_pk)
                {
                    continue;
                }
            }
        }
        let outcome = service.with_wallet(|wallet| {
            let is_offender =
                |did: &str| matches!(wallet.check_reputation(did), TrustStatus::KnownOffender(_));
            let own_coords = wallet
                .profile
                .coordinates
                .as_deref()
                .and_then(humoco_market::parse_coordinates_pair);
            humoco_market::accept_envelope_with_writer(
                store,
                env,
                Some(bundle.writer_did.as_str()),
                now_secs,
                max_stored_cards,
                own_coords,
                &is_offender,
            )
        });

        if let Ok(humoco_market::AcceptOutcome::Accepted { did, .. }) = outcome {
            if let Some(stored) = store.cards.get(&did) {
                if stored.card.disclosures.is_empty() {
                    applied_tombstones += 1;
                    if crate::state::clear_contact_picture_on_card_tombstone(address_book, &did) {
                        *contacts_changed = true;
                    }
                } else {
                    count += 1;
                    sync_state
                        .sync_sources_by_did
                        .insert(did.clone(), read_url.to_string());

                    let prev_ids = before_ads_by_did.entry(did.clone()).or_default();
                    for ad in humoco_market::sd_card::active_ads(&stored.card, now_secs) {
                        if prev_ids.insert(ad.id) {
                            new_ads += 1;
                        }
                    }
                    let card_syncs = sanitize_untrusted_sync_descriptors(
                        &stored.card.payload.drops,
                        humoco_market::MAX_CARD_DROPS,
                    );
                    let card_profile = humoco_market::extract_public_profile(&stored.card);
                    let card_coords = humoco_market::extract_card_coordinates(&stored.card);
                    if crate::state::apply_contact_update_from_card(
                        address_book,
                        &did,
                        &card_syncs,
                        Some(&card_profile),
                    ) {
                        *contacts_changed = true;
                    }
                    if crate::state::apply_card_coordinates_to_contact(
                        address_book,
                        &did,
                        card_coords.as_deref(),
                    ) {
                        *contacts_changed = true;
                    }
                    if crate::state::apply_card_cosigner_veto_pub_to_contact(
                        address_book,
                        &did,
                        stored.card.payload.cosigner_veto_pub.as_deref(),
                    ) {
                        *contacts_changed = true;
                    }
                }
            }
        }
    }
    (count, applied_tombstones, new_ads)
}

fn load_card_upload_context(
    state: &AppState,
    session: &SessionToken,
    ui_prefs: &UiPreferences,
    id_ctx: &SyncIdentityContext,
    sync_state: &StoredSyncState,
    now_secs: u64,
    password: Option<&str>,
) -> Result<CardUploadContext, FrontendError> {
    state.with_session_required(
        session,
        "Wallet session changed during card upload preparation",
        |service| {
            let my_pk_bytes = *id_ctx.my_ed_sk.verifying_key().as_bytes();
            let own_profile_opt: Option<StoredOwnMarketProfile> = Some(
                crate::services::market_service::load_own_market_profile_state(
                    state, service, password,
                )?,
            );
            // Include unexpired <jws>~ tombstone cards even when `published == false`.
            let own_card_opt = own_profile_opt.as_ref().and_then(|p| p.last_card.clone());
            let active_own_card = own_card_opt
                .as_ref()
                .filter(|c| now_secs < c.payload.valid_until);

            let reg = state.get_or_load_wot_register(service, password).ok();
            let store = load_store_or_default(service, STORE_MARKET_CARDS, password)
                .map_err(FrontendError::from)?;
            let own_coords = service
                .with_wallet(|wallet| {
                    wallet
                        .profile
                        .coordinates
                        .as_deref()
                        .and_then(humoco_market::parse_coordinates_pair)
                })
                .ok()
                .flatten();

            let mut readers_by_pk: HashMap<[u8; 32], (u8, ed25519_dalek::VerifyingKey)> =
                HashMap::new();
            let mut trust_by_did = HashMap::new();
            let mut offenders = HashSet::new();
            if let Some(ref r) = reg {
                for (did, entry) in &r.own_contacts {
                    let can = canonicalize_did(did).unwrap_or_else(|_| did.clone());
                    trust_by_did.insert(can, entry.level);
                    if let Ok(pk) = human_money_core::crypto::get_pubkey_from_user_id(did) {
                        let offender = is_known_offender(service, did);
                        if entry.level >= ui_prefs.share_min_level && !offender {
                            let bytes = *pk.as_bytes();
                            readers_by_pk
                                .entry(bytes)
                                .and_modify(|(lvl, _)| {
                                    if entry.level > *lvl {
                                        *lvl = entry.level;
                                    }
                                })
                                .or_insert((entry.level, pk));
                        }
                    }
                }
            }
            for sc in store.cards.values() {
                let can = canonicalize_did(&sc.card.payload.did)
                    .unwrap_or_else(|_| sc.card.payload.did.clone());
                if is_known_offender(service, &sc.card.payload.did) {
                    offenders.insert(can);
                }
            }

            let mut prioritized_readers: Vec<(u8, ed25519_dalek::VerifyingKey)> =
                readers_by_pk.into_values().collect();
            prioritized_readers.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| a.1.as_bytes().cmp(b.1.as_bytes()))
            });
            prioritized_readers.truncate(humoco_market::MAX_SLOT_RECIPIENTS);
            let mut readers: Vec<ed25519_dalek::VerifyingKey> =
                prioritized_readers.into_iter().map(|(_, pk)| pk).collect();
            readers.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
            readers.dedup();
            let reader_set: HashSet<[u8; 32]> = readers.iter().map(|k| *k.as_bytes()).collect();

            let mut evicted_candidates: BTreeMap<[u8; 32], ed25519_dalek::VerifyingKey> =
                BTreeMap::new();
            let mut sent_log_ids_by_pk: HashMap<[u8; 32], Vec<String>> = HashMap::new();
            let is_offender_vk = |vk: &ed25519_dalek::VerifyingKey| -> bool {
                human_money_core::crypto::create_user_id(vk)
                    .ok()
                    .is_some_and(|did| is_known_offender(service, &did))
            };
            for (pk_hex, &until) in &sync_state.card_shared_readers_until {
                if until <= now_secs {
                    continue;
                }
                if let Ok(vk) = humoco_market::parse_ed25519_pubkey_hex64(pk_hex) {
                    let bytes = *vk.as_bytes();
                    if bytes != my_pk_bytes && !reader_set.contains(&bytes) && !is_offender_vk(&vk)
                    {
                        evicted_candidates.insert(bytes, vk);
                    }
                }
            }
            for peer_uid in store.sent_log.keys() {
                let Ok(vk) = human_money_core::crypto::get_pubkey_from_user_id(peer_uid) else {
                    continue;
                };
                let pk_bytes = *vk.as_bytes();
                if pk_bytes == my_pk_bytes || reader_set.contains(&pk_bytes) {
                    continue;
                }
                if !is_offender_vk(&vk) {
                    evicted_candidates.insert(pk_bytes, vk);
                    sent_log_ids_by_pk
                        .entry(pk_bytes)
                        .or_default()
                        .push(peer_uid.clone());
                }
            }
            let mut evicted_reader_keys: Vec<ed25519_dalek::VerifyingKey> =
                evicted_candidates.into_values().collect();
            evicted_reader_keys.truncate(humoco_market::MAX_SLOT_RECIPIENTS);
            let mut sent_log_evicted_ids_by_pk: HashMap<[u8; 32], Vec<String>> = HashMap::new();
            for k in &evicted_reader_keys {
                let b = *k.as_bytes();
                if let Some(ids) = sent_log_ids_by_pk.remove(&b) {
                    sent_log_evicted_ids_by_pk.insert(b, ids);
                }
            }

            let mut hasher = sha2::Sha256::new();
            hasher.update(b"active");
            for k in &readers {
                hasher.update(k.as_bytes());
            }
            hasher.update(b"evicted");
            for k in &evicted_reader_keys {
                hasher.update(k.as_bytes());
            }
            let readers_hash = hex::encode(hasher.finalize());

            let active_media_blobs = if !readers.is_empty() {
                seal_active_ad_media_blobs(
                    service,
                    active_own_card,
                    own_profile_opt.as_ref(),
                    now_secs,
                    password,
                )?
            } else {
                Vec::new()
            };

            let muted: HashSet<String> = ui_prefs
                .muted_market_dids
                .iter()
                .map(|d| canonicalize_did(d).unwrap_or_else(|_| d.clone()))
                .filter(|d| !d.is_empty())
                .collect();

            Ok(CardUploadContext {
                own_card_opt,
                readers,
                evicted_reader_keys,
                sent_log_evicted_ids_by_pk,
                readers_hash,
                store,
                own_coords,
                trust_by_did,
                offenders,
                muted,
                active_media_blobs,
            })
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn build_delta_card_blob(
    desired_versions: &BTreeMap<String, u64>,
    prev_base_versions: Option<&BTreeMap<String, u64>>,
    prev_base_size: Option<usize>,
    own_wire_info: Option<&(String, String, u64)>,
    card_by_did: &HashMap<String, &humoco_market::StoredCard>,
    own_coords: Option<(f64, f64)>,
    now_secs: u64,
    trust_level_of: &dyn Fn(&str) -> u8,
    readers: &[ed25519_dalek::VerifyingKey],
    effective_card_max_bytes: usize,
    writer_did: &str,
    writer_signing_key: &ed25519_dalek::SigningKey,
) -> Option<Vec<u8>> {
    let base_vers = prev_base_versions?;
    let any_removed = base_vers
        .keys()
        .any(|did| !desired_versions.contains_key(did));
    let diff_dids: HashSet<String> = desired_versions
        .iter()
        .filter(|(did, v)| base_vers.get(*did) != Some(*v))
        .map(|(did, _)| did.clone())
        .collect();
    if any_removed || diff_dids.is_empty() {
        return None;
    }

    let delta_own_wire = own_wire_info
        .filter(|(did, _, _)| diff_dids.contains(did))
        .map(|(_, w, _)| w.as_str());
    let delta_cards: Vec<&humoco_market::StoredCard> = diff_dids
        .iter()
        .filter_map(|did| card_by_did.get(did).copied())
        .collect();
    let delta_bundle = humoco_market::build_card_bundle(
        delta_own_wire,
        &delta_cards,
        own_coords,
        now_secs,
        trust_level_of,
        readers.len(),
        effective_card_max_bytes,
        writer_did,
        writer_signing_key,
    )
    .ok()?;
    let base_sz = prev_base_size.unwrap_or(0);
    humoco_market::seal_slot_blob(&delta_bundle, readers, effective_card_max_bytes)
        .ok()
        .filter(|blob| {
            blob.len() <= DELTA_MAX_BYTES
                && blob.len().saturating_mul(4) <= base_sz
                && base_sz.saturating_add(blob.len()) <= effective_card_max_bytes
        })
}

fn seal_base_card_blob(
    use_tomb_only: bool,
    tomb_bytes_opt: Option<&Vec<u8>>,
    full_bundle: &humoco_market::CardBundle,
    readers: &[ed25519_dalek::VerifyingKey],
    evicted_reader_keys: &[ed25519_dalek::VerifyingKey],
    effective_card_max_bytes: usize,
) -> Result<Vec<u8>, humoco_market::MarketError> {
    match (use_tomb_only, tomb_bytes_opt) {
        (true, Some(tb)) => {
            humoco_market::seal_slot_payload(tb, evicted_reader_keys, effective_card_max_bytes)
        }
        (false, Some(tb)) if !full_bundle.envelopes.is_empty() => {
            let fb = humoco_market::encode_signed_card_bundle(full_bundle)?;
            humoco_market::seal_multi_class_slot_blob(
                &[
                    (fb.as_slice(), readers),
                    (tb.as_slice(), evicted_reader_keys),
                ],
                effective_card_max_bytes,
            )
        }
        (false, Some(tb)) => {
            humoco_market::seal_slot_payload(tb, evicted_reader_keys, effective_card_max_bytes)
        }
        (_, None) => humoco_market::seal_slot_blob(full_bundle, readers, effective_card_max_bytes),
    }
}

#[allow(clippy::too_many_arguments)]
async fn delete_stale_card_slots(
    client: &reqwest::Client,
    state: &AppState,
    session: &SessionToken,
    id_ctx: &SyncIdentityContext,
    upload_targets: &[humoco_market::DropDescriptor],
    now_secs: u64,
    sync_state: &mut StoredSyncState,
    errors: &mut super::SyncErrorTracker,
) -> bool {
    let mut all_targets_succeeded = true;

    for drop_desc in upload_targets {
        if !state.is_generation_current(session.generation) {
            return false;
        }
        let target_key = normalize_sync_url(&drop_desc.write_url);
        if target_key.is_empty() {
            continue;
        }
        if state.is_origin_cooling_down(&drop_desc.write_url, std::time::Instant::now()) {
            all_targets_succeeded = false;
            errors.push(format!(
                "Card slot DELETE on {} deferred: server origin cooling down after HTTP 429",
                drop_desc.write_url
            ));
            continue;
        }
        let signer = DropChannelSigner::from_identity(id_ctx, drop_desc);
        let mut target_ok = true;
        for slot_ch in ["card", "card_delta"] {
            if state.is_origin_channel_write_unauthorized(
                &drop_desc.write_url,
                slot_ch,
                std::time::Instant::now(),
            ) {
                log::debug!(
                    "Card {} slot DELETE on {} skipped: channel recently returned HTTP 403",
                    slot_ch,
                    drop_desc.write_url
                );
                target_ok = false;
                all_targets_succeeded = false;
                continue;
            }
            match signer.sign_request(
                "DELETE",
                slot_ch,
                now_secs,
                &sync_client::generate_sync_nonce(),
                b"",
            ) {
                Ok(signed) => {
                    if let Err(e) =
                        sync_client::delete_slot(client, &drop_desc.write_url, &signed, slot_ch)
                            .await
                    {
                        target_ok = false;
                        all_targets_succeeded = false;
                        errors.record_channel_sync_error(
                            state,
                            &drop_desc.write_url,
                            slot_ch,
                            &e,
                            format!(
                                "Failed to delete stale card slot on {}: {}",
                                drop_desc.write_url, e
                            ),
                        );
                    } else {
                        state.clear_write_unauthorized_channel(&drop_desc.write_url, slot_ch);
                    }
                }
                Err(e) => {
                    target_ok = false;
                    all_targets_succeeded = false;
                    errors.push(format!(
                        "Failed to sign stale card DELETE for {}: {}",
                        drop_desc.write_url, e
                    ));
                }
            }
        }
        if target_ok {
            sync_state
                .card_base_uploaded_at_by_write_url
                .remove(&target_key);
            sync_state.card_base_size_by_write_url.remove(&target_key);
            sync_state
                .card_base_versions_by_write_url
                .remove(&target_key);
            sync_state
                .card_delta_active_by_write_url
                .remove(&target_key);
            sync_state
                .card_last_uploaded_versions_by_write_url
                .remove(&target_key);
        }
    }

    if all_targets_succeeded {
        sync_state.last_readers_hash = None;
    }
    true
}

/// Uploads encrypted business card bundles (base, delta, and revocation tombstones) plus active ad media blobs.
/// Returns the set of currently active ad media `blob_id`s for downstream orphan GC.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn sync_card_upload_channel(
    client: &reqwest::Client,
    state: &AppState,
    session: &SessionToken,
    ui_prefs: &UiPreferences,
    security_policy: &SecurityPolicy,
    own_sync: Option<&FrontendSyncDescriptor>,
    id_ctx: &SyncIdentityContext,
    force_upload: Option<bool>,
    now_secs: u64,
    password: Option<&str>,
    sync_state: &mut StoredSyncState,
    uploaded_to: &mut usize,
    errors: &mut super::SyncErrorTracker,
) -> Option<CardUploadOutcome> {
    if !ui_prefs.market_sync_enabled {
        return None;
    }
    let upload_targets = collect_upload_targets_for_channel(security_policy, own_sync, "card");
    if upload_targets.is_empty() {
        return None;
    }
    let ctx = match load_card_upload_context(
        state, session, ui_prefs, id_ctx, sync_state, now_secs, password,
    ) {
        Ok(c) => c,
        Err(e) => {
            errors.push(format!("Card upload context failed: {}", e.message));
            return None;
        }
    };
    let active_own_card = ctx
        .own_card_opt
        .as_ref()
        .filter(|c| now_secs < c.payload.valid_until);
    let mut active_media_blob_ids: HashSet<String> = HashSet::new();
    let mut pruned_sent_log_ids: Vec<String> = Vec::new();
    let has_stale_slots = sync_state.last_readers_hash.is_some()
        || !sync_state.card_base_uploaded_at_by_write_url.is_empty()
        || !sync_state.card_delta_active_by_write_url.is_empty();

    if !ctx.readers.is_empty() || (active_own_card.is_some() && !ctx.evicted_reader_keys.is_empty())
    {
        let own_wire_info: Option<(String, String, u64)> = active_own_card.and_then(|own_card| {
            let own_key = own_card.payload.did.clone();
            humoco_market::render_wire(own_card, 1, humoco_market::WireFilter::Full)
                .map(|wire| (own_key, wire, own_card.payload.v))
        });
        let own_tombstone_bundle: Option<humoco_market::CardBundle> =
            active_own_card.and_then(|own_card| {
                humoco_market::sign_card_bundle(
                    vec![humoco_market::CardEnvelope {
                        hops: 1,
                        card_wire: format!("{}~", own_card.jws),
                    }],
                    &id_ctx.my_did,
                    &id_ctx.my_ed_sk,
                )
                .ok()
            });

        let trust_by_did = &ctx.trust_by_did;
        let trust_level_of = |did: &str| -> u8 {
            let can = canonicalize_did(did).unwrap_or_else(|_| did.to_string());
            trust_by_did.get(&can).copied().unwrap_or(0)
        };

        let my_can_did = canonicalize_did(&id_ctx.my_did).ok();
        let sole_reader_pk = (ctx.readers.len() == 1).then(|| *ctx.readers[0].as_bytes());
        let mut wire_meta: HashMap<String, (String, u64)> = HashMap::new();
        let mut card_by_did: HashMap<String, &humoco_market::StoredCard> = HashMap::new();

        if let Some((ref own_did, ref own_wire, own_v)) = own_wire_info {
            wire_meta.insert(own_wire.clone(), (own_did.clone(), own_v));
        }

        let mut forward_candidates: Vec<&humoco_market::StoredCard> = Vec::new();
        for sc in ctx.store.cards.values() {
            if sc.card.payload.valid_until <= now_secs {
                continue;
            }
            let can = canonicalize_did(&sc.card.payload.did)
                .unwrap_or_else(|_| sc.card.payload.did.clone());
            if my_can_did.as_deref() == Some(can.as_str())
                || ctx.offenders.contains(&can)
                || ctx.muted.contains(&can)
            {
                continue;
            }
            if let Some(sole_pk) = sole_reader_pk {
                if human_money_core::crypto::get_pubkey_from_user_id(&sc.card.payload.did)
                    .ok()
                    .is_some_and(|pk| *pk.as_bytes() == sole_pk)
                {
                    continue;
                }
            }
            if let Some(env) = humoco_market::forward_envelope(sc) {
                let card_key = sc.card.payload.did.clone();
                wire_meta.insert(env.card_wire, (card_key.clone(), sc.card.payload.v));
                card_by_did.insert(card_key, sc);
                forward_candidates.push(sc);
            }
        }

        for (blob_id, _) in &ctx.active_media_blobs {
            active_media_blob_ids.insert(blob_id.clone());
        }

        let should_publish =
            own_wire_info.is_some() || (!forward_candidates.is_empty() && !ctx.readers.is_empty());

        if should_publish {
            let readers_changed =
                sync_state.last_readers_hash.as_deref() != Some(&ctx.readers_hash);
            let heartbeat_due = now_secs.saturating_sub(sync_state.last_upload_at.unwrap_or(0))
                >= SYNC_HEARTBEAT_SECS;
            let mut any_card_uploaded = false;
            let mut any_card_failed = false;
            let mut any_tombstone_uploaded = false;

            for drop_desc in &upload_targets {
                if !state.is_generation_current(session.generation) {
                    return None;
                }
                let target_key = normalize_sync_url(&drop_desc.write_url);
                if target_key.is_empty() {
                    continue;
                }
                if state.is_origin_cooling_down(&drop_desc.write_url, std::time::Instant::now()) {
                    any_card_failed = true;
                    errors.push(format!(
                        "Card upload to {} deferred: server origin cooling down after HTTP 429",
                        drop_desc.write_url
                    ));
                    continue;
                }
                if state.is_origin_channel_write_unauthorized(
                    &drop_desc.write_url,
                    "card",
                    std::time::Instant::now(),
                ) {
                    log::debug!(
                        "Card upload to {} skipped: card channel recently returned HTTP 403",
                        drop_desc.write_url
                    );
                    continue;
                }

                let effective_card_max_bytes = ensure_cached_channel_max_bytes(
                    client,
                    sync_state,
                    id_ctx,
                    drop_desc,
                    "card",
                    SYNC_CARD_MAX_BYTES,
                )
                .await;
                if !state.is_generation_current(session.generation) {
                    return None;
                }

                let tomb_bytes_opt: Option<Vec<u8>> = if !ctx.evicted_reader_keys.is_empty() {
                    own_tombstone_bundle
                        .as_ref()
                        .and_then(|tb| humoco_market::encode_signed_card_bundle(tb).ok())
                } else {
                    None
                };

                let (full_bundle, use_tomb_only) = if ctx.readers.is_empty() {
                    let tb = match own_tombstone_bundle.clone() {
                        Some(tb) => tb,
                        None => match humoco_market::sign_card_bundle(
                            Vec::new(),
                            &id_ctx.my_did,
                            &id_ctx.my_ed_sk,
                        ) {
                            Ok(b) => b,
                            Err(e) => {
                                any_card_failed = true;
                                errors.push(format!("Card bundle signing failed: {}", e));
                                continue;
                            }
                        },
                    };
                    (tb, true)
                } else {
                    let tomb_overhead = if let Some(ref tb) = tomb_bytes_opt {
                        humoco_market::slot_overhead_bytes(ctx.evicted_reader_keys.len())
                            .unwrap_or(8_250)
                            .saturating_add(tb.len())
                            .saturating_add(64)
                    } else {
                        0
                    };
                    let active_budget = effective_card_max_bytes.saturating_sub(tomb_overhead);
                    let built = match humoco_market::build_card_bundle(
                        own_wire_info.as_ref().map(|(_, w, _)| w.as_str()),
                        &forward_candidates,
                        ctx.own_coords,
                        now_secs,
                        &trust_level_of,
                        ctx.readers.len(),
                        active_budget,
                        &id_ctx.my_did,
                        &id_ctx.my_ed_sk,
                    ) {
                        Ok(b) => b,
                        Err(e) => {
                            any_card_failed = true;
                            errors.push(format!("Card bundle signing failed: {}", e));
                            continue;
                        }
                    };
                    (built, false)
                };

                if !full_bundle.envelopes.is_empty() || tomb_bytes_opt.is_some() {
                    let mut desired_versions: BTreeMap<String, u64> = BTreeMap::new();
                    if use_tomb_only {
                        if let Some((ref own_did, _, own_v)) = own_wire_info {
                            desired_versions.insert(own_did.clone(), own_v);
                        }
                    } else {
                        for env in &full_bundle.envelopes {
                            if let Some((did, v)) = wire_meta.get(&env.card_wire) {
                                desired_versions.insert(did.clone(), *v);
                            }
                        }
                    }

                    let prev_base_at = sync_state
                        .card_base_uploaded_at_by_write_url
                        .get(&target_key)
                        .copied();
                    let prev_base_size = sync_state
                        .card_base_size_by_write_url
                        .get(&target_key)
                        .copied();
                    let prev_base_versions = sync_state
                        .card_base_versions_by_write_url
                        .get(&target_key)
                        .cloned();
                    let prev_last_versions = sync_state
                        .card_last_uploaded_versions_by_write_url
                        .get(&target_key)
                        .cloned();
                    let delta_active = sync_state
                        .card_delta_active_by_write_url
                        .get(&target_key)
                        .copied()
                        .unwrap_or(false);
                    let base_fresh = prev_base_at
                        .is_some_and(|ts| now_secs.saturating_sub(ts) < SYNC_BASE_MAX_AGE_SECS);

                    let skip_card_put = force_upload != Some(true)
                        && !readers_changed
                        && base_fresh
                        && !heartbeat_due
                        && prev_last_versions.as_ref() == Some(&desired_versions);

                    if skip_card_put
                        && delta_active
                        && prev_base_versions.as_ref() == Some(&desired_versions)
                        && delete_delta_card_slot(client, id_ctx, drop_desc, now_secs).await
                    {
                        sync_state
                            .card_delta_active_by_write_url
                            .insert(target_key.clone(), false);
                    }

                    if !skip_card_put {
                        let maybe_delta_blob = if !readers_changed
                            && base_fresh
                            && tomb_bytes_opt.is_none()
                            && !use_tomb_only
                        {
                            build_delta_card_blob(
                                &desired_versions,
                                prev_base_versions.as_ref(),
                                prev_base_size,
                                own_wire_info.as_ref(),
                                &card_by_did,
                                ctx.own_coords,
                                now_secs,
                                &trust_level_of,
                                &ctx.readers,
                                effective_card_max_bytes,
                                &id_ctx.my_did,
                                &id_ctx.my_ed_sk,
                            )
                        } else {
                            None
                        };

                        let signer = DropChannelSigner::from_identity(id_ctx, drop_desc);

                        if let Some(delta_blob) = maybe_delta_blob.filter(|_| {
                            !state.is_origin_channel_write_unauthorized(
                                &drop_desc.write_url,
                                "card_delta",
                                std::time::Instant::now(),
                            )
                        }) {
                            match signer.sign_request(
                                "PUT",
                                "card_delta",
                                now_secs,
                                &sync_client::generate_sync_nonce(),
                                &delta_blob,
                            ) {
                                Ok(signed) => {
                                    match sync_client::put_slot(
                                        client,
                                        &drop_desc.write_url,
                                        &signed,
                                        "card_delta",
                                        &delta_blob,
                                        None,
                                    )
                                    .await
                                    {
                                        Ok(PutSlotOutcome::Saved { .. }) => {
                                            state.update_sync_quota_exceeded(
                                                &drop_desc.write_url,
                                                "card_delta",
                                                false,
                                            );
                                            state.clear_write_unauthorized_channel(
                                                &drop_desc.write_url,
                                                "card_delta",
                                            );
                                            *uploaded_to += 1;
                                            any_card_uploaded = true;
                                            sync_state
                                                .card_delta_active_by_write_url
                                                .insert(target_key.clone(), true);
                                            sync_state
                                                .card_last_uploaded_versions_by_write_url
                                                .insert(target_key.clone(), desired_versions);
                                        }
                                        Ok(PutSlotOutcome::PreconditionFailed { .. }) => {
                                            any_card_failed = true;
                                            errors.push(format!(
                                                "Upload delta to {}: Precondition failed (ETag)",
                                                drop_desc.write_url
                                            ));
                                        }
                                        Err(e) => {
                                            if e.http_status() == Some(413) {
                                                sync_state.channel_max_bytes_by_write_url.remove(
                                                    &super::channel_reader::channel_max_bytes_key(
                                                        &drop_desc.write_url,
                                                        "card",
                                                    ),
                                                );
                                            }
                                            any_card_failed = true;
                                            errors.record_channel_sync_error(
                                                state,
                                                &drop_desc.write_url,
                                                "card_delta",
                                                &e,
                                                format!(
                                                    "Upload delta to {}: {}",
                                                    drop_desc.write_url, e
                                                ),
                                            );
                                        }
                                    }
                                }
                                Err(e) => {
                                    any_card_failed = true;
                                    errors.push(format!(
                                        "Signing delta error for {}: {}",
                                        drop_desc.write_url, e
                                    ));
                                }
                            }
                        } else {
                            match seal_base_card_blob(
                                use_tomb_only,
                                tomb_bytes_opt.as_ref(),
                                &full_bundle,
                                &ctx.readers,
                                &ctx.evicted_reader_keys,
                                effective_card_max_bytes,
                            ) {
                                Ok(base_blob) => {
                                    let base_len = base_blob.len();
                                    match signer.sign_request(
                                        "PUT",
                                        "card",
                                        now_secs,
                                        &sync_client::generate_sync_nonce(),
                                        &base_blob,
                                    ) {
                                        Ok(signed) => {
                                            match sync_client::put_slot(
                                                client,
                                                &drop_desc.write_url,
                                                &signed,
                                                "card",
                                                &base_blob,
                                                None,
                                            )
                                            .await
                                            {
                                                Ok(PutSlotOutcome::Saved { .. }) => {
                                                    state.update_sync_quota_exceeded(
                                                        &drop_desc.write_url,
                                                        "card",
                                                        false,
                                                    );
                                                    state.clear_write_unauthorized_channel(
                                                        &drop_desc.write_url,
                                                        "card",
                                                    );
                                                    *uploaded_to += 1;
                                                    any_card_uploaded = true;
                                                    if tomb_bytes_opt.is_some() {
                                                        any_tombstone_uploaded = true;
                                                    }
                                                    sync_state
                                                        .card_base_uploaded_at_by_write_url
                                                        .insert(target_key.clone(), now_secs);
                                                    sync_state
                                                        .card_base_size_by_write_url
                                                        .insert(target_key.clone(), base_len);
                                                    sync_state
                                                        .card_base_versions_by_write_url
                                                        .insert(
                                                            target_key.clone(),
                                                            desired_versions.clone(),
                                                        );
                                                    sync_state
                                                        .card_last_uploaded_versions_by_write_url
                                                        .insert(
                                                            target_key.clone(),
                                                            desired_versions,
                                                        );
                                                    let delta_cleared = if delta_active {
                                                        delete_delta_card_slot(
                                                            client, id_ctx, drop_desc, now_secs,
                                                        )
                                                        .await
                                                    } else {
                                                        true
                                                    };
                                                    sync_state
                                                        .card_delta_active_by_write_url
                                                        .insert(target_key.clone(), !delta_cleared);
                                                }
                                                Ok(PutSlotOutcome::PreconditionFailed {
                                                    ..
                                                }) => {
                                                    any_card_failed = true;
                                                    errors.push(format!(
                                                        "Upload to {}: Precondition failed (ETag)",
                                                        drop_desc.write_url
                                                    ));
                                                }
                                                Err(e) => {
                                                    if e.http_status() == Some(413) {
                                                        sync_state
                                                            .channel_max_bytes_by_write_url
                                                            .remove(
                                                                &super::channel_reader::channel_max_bytes_key(
                                                                    &drop_desc.write_url,
                                                                    "card",
                                                                ),
                                                            );
                                                    }
                                                    any_card_failed = true;
                                                    errors.record_channel_sync_error(
                                                        state,
                                                        &drop_desc.write_url,
                                                        "card",
                                                        &e,
                                                        format!(
                                                            "Upload to {}: {}",
                                                            drop_desc.write_url, e
                                                        ),
                                                    );
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            any_card_failed = true;
                                            errors.push(format!(
                                                "Signing error for {}: {}",
                                                drop_desc.write_url, e
                                            ));
                                        }
                                    }
                                }
                                Err(e) => {
                                    any_card_failed = true;
                                    errors.push(format!("Failed to seal slot blob: {}", e));
                                }
                            }
                        }
                    }
                }

                upload_media_blobs_to_target(
                    client,
                    state,
                    session,
                    id_ctx,
                    drop_desc,
                    &ctx.active_media_blobs,
                    force_upload == Some(true),
                    now_secs,
                    sync_state,
                    errors,
                )
                .await;
            }

            if any_card_uploaded {
                sync_state.last_upload_at = Some(now_secs);
                sync_state
                    .card_shared_readers_until
                    .retain(|_, until| *until > now_secs);
                let cap_30d = now_secs.saturating_add(30 * 86_400);
                if let Some(own_card) = active_own_card {
                    if !ctx.readers.is_empty() {
                        if !own_card.disclosures.is_empty() {
                            for pk in &ctx.readers {
                                sync_state.card_shared_readers_until.insert(
                                    hex::encode(pk.as_bytes()),
                                    own_card.payload.valid_until,
                                );
                            }
                        } else {
                            for pk in &ctx.readers {
                                let pk_hex = hex::encode(pk.as_bytes());
                                if let Some(existing_until) =
                                    sync_state.card_shared_readers_until.get_mut(&pk_hex)
                                {
                                    *existing_until =
                                        (*existing_until).min(own_card.payload.valid_until);
                                }
                            }
                        }
                    }
                }
                if any_tombstone_uploaded && !ctx.evicted_reader_keys.is_empty() {
                    for pk in &ctx.evicted_reader_keys {
                        let pk_bytes = pk.as_bytes();
                        let pk_hex = hex::encode(pk_bytes);
                        if let Some(existing_until) =
                            sync_state.card_shared_readers_until.get_mut(&pk_hex)
                        {
                            *existing_until = (*existing_until).min(cap_30d);
                        } else {
                            sync_state.card_shared_readers_until.insert(pk_hex, cap_30d);
                        }
                        if !any_card_failed {
                            if let Some(ids) = ctx.sent_log_evicted_ids_by_pk.get(pk_bytes) {
                                pruned_sent_log_ids.extend(ids.iter().cloned());
                            }
                        }
                    }
                }
                if !any_card_failed {
                    sync_state.last_readers_hash = Some(ctx.readers_hash);
                }
            }
        } else if has_stale_slots
            && !delete_stale_card_slots(
                client,
                state,
                session,
                id_ctx,
                &upload_targets,
                now_secs,
                sync_state,
                errors,
            )
            .await
        {
            return None;
        }
    } else if has_stale_slots
        && !delete_stale_card_slots(
            client,
            state,
            session,
            id_ctx,
            &upload_targets,
            now_secs,
            sync_state,
            errors,
        )
        .await
    {
        return None;
    }

    Some(CardUploadOutcome {
        active_media_blob_ids,
        pruned_sent_log_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{create_test_state, setup_test_app, temp_test_dir, ALICE_PHRASE};

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn test_discover_available_syncs_keeps_revoked_monotonic_over_deprecating() {
        let base_dir = TempDirGuard(temp_test_dir("discover_monotonic_revoked"));
        let password = "TestPassword123!";
        let state = create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));

        let admin_drop_pub = crate::test_support::test_ed25519_pub_hex(0x41);
        let revoked_admin = crate::state::StoredSyncAdmin {
            descriptor: humoco_market::DropDescriptor {
                write_url: "https://revoked-sync.example.org/sync.php".to_string(),
                read_url: "https://revoked-sync.example.org/d".to_string(),
                slot_id: None,
                drop_pub: admin_drop_pub.clone(),
            },
            sync_index: 0,
            data_dir: "d".to_string(),
            max_members: 50,
            max_total_storage_mb: 100,
            max_user_storage_mb: 10,
            policies: Default::default(),
            allow: vec![],
            last_members_hash: Default::default(),
            revocation: Some(SyncRevocationNotice {
                drop_pub: admin_drop_pub.clone(),
                write_url: "https://revoked-sync.example.org/sync.php".to_string(),
                issued_at: 1_760_000_000,
                effective_at: 1_760_000_000,
                reason: Some("Decommissioned".to_string()),
                replacement: None,
                signature: "00".repeat(64),
            }),
        };

        {
            let mut s = state.service.lock().unwrap();
            let mut batch = crate::state::ProfileBatchCommit::new();
            batch.sync_admin(revoked_admin);
            batch.commit(&state, &mut s, Some(password)).unwrap();

            state
                .mutate_security_policy(&mut s, Some(password), |policy| {
                    policy.market_selected_syncs.push(FrontendSyncDescriptor {
                        write_url: "https://revoked-sync.example.org/sync.php".to_string(),
                        read_url: "https://revoked-sync.example.org/d".to_string(),
                        slot_id: None,
                        drop_pub: admin_drop_pub,
                        status: "deprecating".to_string(),
                        sunset_at: Some(9_999_999_999),
                        revocation_reason: Some("Old warning".to_string()),
                        ..Default::default()
                    });
                })
                .unwrap();
        }

        let discovered = discover_available_syncs_impl(Some(password.to_string()), &state)
            .await
            .unwrap();
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].status, "revoked");
        assert_eq!(discovered[0].descriptor.status, "revoked");
        assert!(!discovered[0].is_authorized);
        assert_eq!(
            discovered[0].descriptor.revocation_reason.as_deref(),
            Some("Decommissioned")
        );
    }

    #[tokio::test]
    async fn test_probe_contact_syncs_corrupt_contacts_fails_without_overwrite() {
        let base_dir = TempDirGuard(temp_test_dir("card_sync_corrupt_contacts"));
        let password = "TestPassword123!";
        let service = setup_test_app(&base_dir.0, "Alice", ALICE_PHRASE, password);
        let state = create_test_state(service);

        {
            let mut s = state.service.lock().unwrap();
            s.save_blob(
                crate::state::StorageTier::Sealed,
                crate::state::STORE_ADDRESS_BOOK.key,
                b"{corrupt-contacts",
                Some(password),
            )
            .unwrap();
        }
        state.set_cached_contacts(None);

        let err = probe_contact_syncs_impl(false, Some(password.to_string()), &state)
            .await
            .expect_err("Corrupt address book must abort probe_contact_syncs_impl with Err");
        assert!(
            err.message.contains("Failed to parse")
                && err.message.contains(crate::state::STORE_ADDRESS_BOOK.key),
            "unexpected error: {}",
            err.message
        );

        let stored_raw = {
            let mut s = state.service.lock().unwrap();
            crate::state::load_blob_opt(
                &mut s,
                crate::state::StorageTier::Sealed,
                crate::state::STORE_ADDRESS_BOOK.key,
                Some(password),
            )
            .unwrap()
            .unwrap()
        };
        assert_eq!(stored_raw, b"{corrupt-contacts");
    }

    #[tokio::test]
    async fn test_h1_probe_contact_syncs_preserves_concurrent_add_and_delete() {
        use crate::models::{FrontendContact, FrontendUserProfile};
        use crate::test_support::{MockSyncServer, BOB_PHRASE, CHARLIE_PHRASE, READER1_PHRASE};
        use std::sync::Arc;

        let base_dir = TempDirGuard(temp_test_dir("h1_probe_concurrency"));
        let password = "TestPassword123!";
        let alice_state = Arc::new(create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        )));

        let bob_did = setup_test_app(&base_dir.0.join("bob"), "Bob", BOB_PHRASE, password)
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let del_did = setup_test_app(&base_dir.0.join("del"), "Del", CHARLIE_PHRASE, password)
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let added_did = setup_test_app(&base_dir.0.join("add"), "Add", READER1_PHRASE, password)
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let admin_sk = ed25519_dalek::SigningKey::from_bytes(&[0x42u8; 32]);
        let admin_pub = hex::encode(admin_sk.verifying_key().as_bytes());
        let server = MockSyncServer::start("d-h1".to_string(), admin_pub.clone()).await;

        let mk_ep = |write_url: &str| FrontendSyncDescriptor {
            write_url: write_url.to_string(),
            read_url: String::new(),
            slot_id: None,
            drop_pub: admin_pub.clone(),
            last_seen_at: None,
            last_error_at: None,
            fail_count: 0,
            status: "unverified".to_string(),
            last_probed_at: None,
            ..Default::default()
        };

        {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .save_contact(
                    &mut s,
                    FrontendContact {
                        did: bob_did.clone(),
                        profile: FrontendUserProfile {
                            first_name: Some("Bob".to_string()),
                            ..Default::default()
                        },
                        tags: vec![],
                        added_at: "2026-01-01T00:00:00Z".to_string(),
                        notes: None,
                        trust_level: Some(2),
                        desired_hops: Some(3),
                        has_peer_list: false,
                        peer_list_updated_at: None,
                        syncs: vec![mk_ep(&format!("{}/sync.php", server.base_url))],
                        cosigner_veto_pub: None,
                    },
                    Some(password),
                )
                .unwrap();
            alice_state
                .save_contact(
                    &mut s,
                    FrontendContact {
                        did: del_did.clone(),
                        profile: FrontendUserProfile {
                            first_name: Some("ToDelete".to_string()),
                            ..Default::default()
                        },
                        tags: vec![],
                        added_at: "2026-01-01T00:00:00Z".to_string(),
                        notes: None,
                        trust_level: Some(1),
                        desired_hops: Some(3),
                        has_peer_list: false,
                        peer_list_updated_at: None,
                        syncs: vec![mk_ep(&format!("{}/sync.php", server.base_url))],
                        cosigner_veto_pub: None,
                    },
                    Some(password),
                )
                .unwrap();
        }

        let (hit_rx, release_tx) = server.arm_pause_gate("info");
        let alice_bg = Arc::clone(&alice_state);
        let probe_handle = tokio::spawn(async move {
            probe_contact_syncs_impl(true, Some(password.to_string()), &alice_bg).await
        });

        hit_rx.await.unwrap();

        // Concurrently during probe .await: add AddedContact AND delete ToDelete
        {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .save_contact(
                    &mut s,
                    FrontendContact {
                        did: added_did.clone(),
                        profile: FrontendUserProfile {
                            first_name: Some("AddedDuringProbe".to_string()),
                            ..Default::default()
                        },
                        tags: vec![],
                        added_at: "2026-01-01T00:00:00Z".to_string(),
                        notes: None,
                        trust_level: Some(2),
                        desired_hops: Some(3),
                        has_peer_list: false,
                        peer_list_updated_at: None,
                        syncs: vec![],
                        cosigner_veto_pub: None,
                    },
                    Some(password),
                )
                .unwrap();
            alice_state
                .delete_contact(&mut s, &del_did, Some(password))
                .unwrap();
        }

        release_tx
            .send(true)
            .expect("pause gate receiver must remain active");
        let probed = probe_handle.await.unwrap().unwrap();
        assert_eq!(probed.len(), 1);
        assert_eq!(probed[0].drop_pub, admin_pub);
        assert_ne!(probed[0].status, "unverified");

        let mut s = alice_state.service.lock().unwrap();
        let contacts = alice_state.load_contacts(&mut s, Some(password)).unwrap();
        assert!(
            contacts.iter().any(|c| c.did == added_did),
            "Concurrently added contact must NOT be overwritten by probe snapshot"
        );
        assert!(
            !contacts.iter().any(|c| c.did == del_did),
            "Concurrently deleted contact must NOT be resurrected by probe snapshot"
        );
        let bob_c = contacts.iter().find(|c| c.did == bob_did).unwrap();
        assert_ne!(bob_c.syncs[0].status, "unverified");
        assert!(bob_c.syncs[0].last_probed_at.is_some());
    }

    #[tokio::test]
    async fn s10_x3_set_selected_upload_syncs_atomic_and_drops_market_lock_before_locator_enqueue()
    {
        use crate::models::{FrontendSaveMyMarketProfileRequest, FrontendUserProfile};
        use crate::services::market_service::save_my_market_profile_impl;
        use std::sync::Arc;
        use std::time::Duration;

        let base_dir = TempDirGuard(crate::test_support::temp_test_dir(
            "s10_x3_selected_syncs_lock_order",
        ));
        let password = "StrongPw-S10-X3!";
        let alice_svc = crate::test_support::setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            crate::test_support::ALICE_PHRASE,
            password,
        );
        let state = Arc::new(crate::test_support::create_test_state(alice_svc));

        save_my_market_profile_impl(
            FrontendSaveMyMarketProfileRequest {
                profile: FrontendUserProfile {
                    first_name: Some("Alice".to_string()),
                    ..Default::default()
                },
                visibility: Default::default(),
                skills: vec![],
                max_hops: 2,
                validity_years: 2,
                allow_inquiries: true,
                published: Some(true),
            },
            Some(password.to_string()),
            &state,
        )
        .unwrap();

        let desc = FrontendSyncDescriptor {
            write_url: "https://sync-a.example.org/sync.php".to_string(),
            read_url: "https://sync-a.example.org/d".to_string(),
            slot_id: None,
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x11),
            status: "active".to_string(),
            ..Default::default()
        };

        // Hold recovery_op_lock while set_selected_upload_syncs_impl runs.
        // Because market_op_lock MUST be dropped before enqueue_guardian_locator_updates_if_configured,
        // this task holding recovery_op_lock can acquire market_op_lock without deadlocking.
        let recovery_guard = state.recovery_op_lock.lock().await;
        let state_bg = Arc::clone(&state);
        let desc_bg = desc.clone();
        let handle = tokio::spawn(async move {
            set_selected_upload_syncs_impl(vec![desc_bg], Some(password.to_string()), &state_bg)
                .await
        });

        // Wait until the atomic SecurityPolicy + OwnMarketProfile commit has completed.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if state
                    .cache_security_policy()
                    .is_some_and(|p| p.market_selected_syncs.len() == 1)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect(
            "set_selected_upload_syncs_impl must persist policy while recovery_op_lock is held",
        );

        // market_op_lock MUST already be released before enqueue_guardian_locator_updates_if_configured waits on recovery_op_lock.
        let market_guard =
            tokio::time::timeout(Duration::from_secs(5), state.market_op_lock.lock())
                .await
                .expect("S10-X3: market_op_lock must be dropped before guardian locator enqueue");
        drop(market_guard);
        drop(recovery_guard);

        let saved = handle.await.unwrap().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            state
                .cache_security_policy()
                .unwrap()
                .market_selected_syncs
                .len(),
            1
        );
        let own_prof = state.cache_own_market_profile().unwrap();
        let drops = own_prof.last_card.unwrap().payload.drops;
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].write_url, "https://sync-a.example.org/sync.php");
    }

    #[tokio::test]
    async fn test_revoked_own_sync_allows_contact_probe_and_friend_auto_activation() {
        use crate::models::{FrontendContact, FrontendUserProfile};
        use crate::test_support::{MockSyncServer, ALICE_PHRASE, BOB_PHRASE};

        let base_dir = TempDirGuard(temp_test_dir("revoked_own_sync_friend_activation"));
        let password = "TestPassword123!";
        let bob_state = create_test_state(setup_test_app(
            &base_dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        ));
        let alice_did = setup_test_app(&base_dir.0.join("alice"), "Alice", ALICE_PHRASE, password)
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let server_admin_pub = crate::test_support::test_ed25519_pub_hex(0x21);
        let server = MockSyncServer::start("d-friend".to_string(), server_admin_pub.clone()).await;

        let bob_signing_key = {
            let s = bob_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_w, id| id.signing_key.clone())
                .unwrap()
        };
        let stealth_pk =
            humoco_market::derive_member_stealth_pubkey(&bob_signing_key, &server_admin_pub)
                .unwrap();
        server.members.lock().unwrap().push(stealth_pk);

        let own_drop_pub = crate::test_support::test_ed25519_pub_hex(0x31);
        let revoked_admin = crate::state::StoredSyncAdmin {
            descriptor: humoco_market::DropDescriptor {
                write_url: "https://revoked-own.example.org/sync.php".to_string(),
                read_url: "https://revoked-own.example.org/d-own".to_string(),
                slot_id: None,
                drop_pub: own_drop_pub.clone(),
            },
            sync_index: 0,
            data_dir: "d-own".to_string(),
            max_members: 50,
            max_total_storage_mb: 100,
            max_user_storage_mb: 10,
            policies: Default::default(),
            allow: vec![],
            last_members_hash: Default::default(),
            revocation: Some(SyncRevocationNotice {
                drop_pub: own_drop_pub,
                write_url: "https://revoked-own.example.org/sync.php".to_string(),
                issued_at: 1_760_000_000,
                effective_at: 1_760_000_000,
                reason: Some("Decommissioned".to_string()),
                replacement: None,
                signature: "00".repeat(64),
            }),
        };

        let now = sync_client::current_unix_timestamp();
        {
            let mut s = bob_state.service.lock().unwrap();
            let mut batch = crate::state::ProfileBatchCommit::new();
            batch.sync_admin(revoked_admin);
            batch.commit(&bob_state, &mut s, Some(password)).unwrap();

            bob_state
                .save_contact(
                    &mut s,
                    FrontendContact {
                        did: alice_did,
                        profile: FrontendUserProfile {
                            first_name: Some("Alice".to_string()),
                            ..Default::default()
                        },
                        tags: vec![],
                        added_at: "2026-01-01T00:00:00Z".to_string(),
                        notes: None,
                        trust_level: Some(2),
                        desired_hops: Some(3),
                        has_peer_list: false,
                        peer_list_updated_at: None,
                        syncs: vec![FrontendSyncDescriptor {
                            write_url: format!("{}/sync.php", server.base_url),
                            read_url: format!("{}/d-friend", server.base_url),
                            slot_id: None,
                            drop_pub: server_admin_pub.clone(),
                            last_seen_at: None,
                            last_error_at: None,
                            fail_count: 0,
                            status: "pending_auth".to_string(),
                            last_probed_at: Some(now.saturating_sub(120)),
                            ..Default::default()
                        }],
                        cosigner_veto_pub: None,
                    },
                    Some(password),
                )
                .unwrap();
        }

        let auth = bob_state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(password))
            .unwrap();
        let probed = probe_contact_syncs_with_session(&auth.token, false, auth.pw(), &bob_state)
            .await
            .unwrap();

        assert_eq!(
            probed.len(),
            1,
            "Revoked own sync must not suppress contact sync re-probing (force=false)"
        );
        assert_eq!(probed[0].status, "active");

        let policy = {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .get_or_load_security_policy(&mut s, Some(password))
                .unwrap()
        };
        assert_eq!(
            policy.market_selected_syncs.len(),
            1,
            "Revoked own sync must not block auto-activating a healthy friend sync"
        );
        assert_eq!(policy.market_selected_syncs[0].drop_pub, server_admin_pub);
        assert_eq!(policy.market_selected_syncs[0].status, "active");
    }

    #[test]
    fn test_contact_display_label_skip_probe_and_apply_fields_invariants() {
        use crate::models::{FrontendContact, FrontendUserProfile};

        let mk_contact =
            |first: Option<&str>, last: Option<&str>, org: Option<&str>| FrontendContact {
                did: "did:key:z6MkFallbackDid".to_string(),
                profile: FrontendUserProfile {
                    first_name: first.map(str::to_string),
                    last_name: last.map(str::to_string),
                    organization: org.map(str::to_string),
                    ..Default::default()
                },
                tags: vec![],
                added_at: String::new(),
                notes: None,
                trust_level: None,
                desired_hops: None,
                has_peer_list: false,
                peer_list_updated_at: None,
                syncs: vec![],
                cosigner_veto_pub: None,
            };
        assert_eq!(
            contact_display_label(&mk_contact(Some(" Alice "), Some(" Doe "), Some("Org"))),
            "Alice Doe"
        );
        assert_eq!(
            contact_display_label(&mk_contact(Some(" Alice "), None, Some("Org"))),
            "Alice"
        );
        assert_eq!(
            contact_display_label(&mk_contact(Some("  "), Some(" Doe "), Some("Org"))),
            "Doe"
        );
        assert_eq!(
            contact_display_label(&mk_contact(None, None, Some("Bakery"))),
            "Bakery"
        );
        assert_eq!(
            contact_display_label(&mk_contact(None, None, None)),
            "Unbenannter Kontakt"
        );

        let now = 10_000u64;
        let base_ep = FrontendSyncDescriptor {
            write_url: "https://s.example/sync.php".to_string(),
            read_url: "https://s.example/d".to_string(),
            slot_id: Some("slot-target".to_string()),
            drop_pub: "aa".repeat(32),
            status: "active".to_string(),
            last_probed_at: Some(now - 59),
            ..Default::default()
        };
        type SkipCase<'a> = (
            &'a str,
            bool,
            bool,
            &'a str,
            u32,
            Option<u64>,
            bool,
            &'a str,
            &'a str,
        );
        let skip_cases: &[SkipCase<'_>] = &[
            (
                "healthy_active",
                true,
                false,
                "active",
                0,
                Some(now - 59),
                true,
                "https://r",
                "aa",
            ),
            (
                "healthy_forced",
                true,
                true,
                "active",
                0,
                Some(now - 59),
                false,
                "https://r",
                "aa",
            ),
            (
                "healthy_unverified",
                true,
                false,
                "unverified",
                0,
                Some(now - 59),
                false,
                "https://r",
                "aa",
            ),
            (
                "healthy_no_read",
                true,
                false,
                "active",
                0,
                Some(now - 59),
                false,
                "",
                "aa",
            ),
            (
                "healthy_no_pub",
                true,
                false,
                "active",
                0,
                Some(now - 59),
                false,
                "https://r",
                "",
            ),
            (
                "no_ts",
                false,
                false,
                "active",
                0,
                None,
                false,
                "https://r",
                "aa",
            ),
            (
                "future_ts",
                false,
                false,
                "active",
                0,
                Some(now + 1),
                false,
                "https://r",
                "aa",
            ),
            (
                "exact_now",
                false,
                false,
                "active",
                0,
                Some(now),
                true,
                "https://r",
                "aa",
            ),
            (
                "unverified_recent",
                false,
                false,
                "unverified",
                0,
                Some(now),
                false,
                "https://r",
                "aa",
            ),
            (
                "pending_f3_59",
                false,
                false,
                "pending_auth",
                3,
                Some(now - 59),
                true,
                "https://r",
                "aa",
            ),
            (
                "pending_f3_60",
                false,
                false,
                "pending_auth",
                3,
                Some(now - 60),
                false,
                "https://r",
                "aa",
            ),
            (
                "pending_f4_299",
                false,
                false,
                "pending_auth",
                4,
                Some(now - 299),
                true,
                "https://r",
                "aa",
            ),
            (
                "pending_f4_300",
                false,
                false,
                "pending_auth",
                4,
                Some(now - 300),
                false,
                "https://r",
                "aa",
            ),
            (
                "unreach_f1_119",
                false,
                false,
                "unreachable",
                1,
                Some(now - 119),
                true,
                "https://r",
                "aa",
            ),
            (
                "unreach_f1_120",
                false,
                false,
                "unreachable",
                1,
                Some(now - 120),
                false,
                "https://r",
                "aa",
            ),
            (
                "unreach_f4_899",
                false,
                false,
                "unreachable",
                4,
                Some(now - 899),
                true,
                "https://r",
                "aa",
            ),
            (
                "unreach_f4_900",
                false,
                false,
                "unreachable",
                4,
                Some(now - 900),
                false,
                "https://r",
                "aa",
            ),
            (
                "revoked_3599",
                false,
                false,
                "revoked",
                0,
                Some(now - 3599),
                true,
                "https://r",
                "aa",
            ),
            (
                "revoked_3600",
                false,
                false,
                "revoked",
                0,
                Some(now - 3600),
                false,
                "https://r",
                "aa",
            ),
            (
                "active_59",
                false,
                false,
                "active",
                0,
                Some(now - 59),
                true,
                "https://r",
                "aa",
            ),
            (
                "active_60",
                false,
                false,
                "active",
                0,
                Some(now - 60),
                false,
                "https://r",
                "aa",
            ),
        ];
        for (name, has_healthy, force, status, fails, last_ts, expected, read, pubk) in skip_cases {
            let mut ep = base_ep.clone();
            ep.status = (*status).to_string();
            ep.fail_count = *fails;
            ep.last_probed_at = *last_ts;
            ep.read_url = (*read).to_string();
            ep.drop_pub = (*pubk).to_string();
            assert_eq!(
                should_skip_endpoint_probe(&ep, *has_healthy, *force, now),
                *expected,
                "case {name}"
            );
        }

        let probed = FrontendSyncDescriptor {
            write_url: "https://s.example/new.php".to_string(),
            read_url: "https://s.example/d-new".to_string(),
            slot_id: Some("foreign-slot".to_string()),
            drop_pub: "BB".repeat(32),
            last_seen_at: Some(200),
            last_error_at: Some(150),
            fail_count: 2,
            status: "deprecating".to_string(),
            last_probed_at: Some(201),
            sunset_at: Some(999),
            revocation_reason: Some("Moving".to_string()),
            replacement: Some(crate::models::FrontendSyncReplacementTarget {
                write_url: "https://next.example/sync.php".to_string(),
                read_url: "https://next.example/d".to_string(),
                drop_pub: "cc".repeat(32),
            }),
        };

        let mut target_empty_pub = base_ep.clone();
        target_empty_pub.drop_pub = "  ".to_string();
        apply_probe_result_fields(&mut target_empty_pub, &probed);
        assert_eq!(target_empty_pub.slot_id.as_deref(), Some("slot-target"));
        assert_eq!(target_empty_pub.drop_pub, "BB".repeat(32));
        assert_eq!(target_empty_pub.write_url, "https://s.example/new.php");
        assert_eq!(target_empty_pub.read_url, "https://s.example/d-new");
        assert_eq!(target_empty_pub.last_seen_at, Some(200));
        assert_eq!(target_empty_pub.last_error_at, Some(150));
        assert_eq!(target_empty_pub.fail_count, 2);
        assert_eq!(target_empty_pub.status, "deprecating");
        assert_eq!(target_empty_pub.last_probed_at, Some(201));
        assert_eq!(target_empty_pub.sunset_at, Some(999));
        assert_eq!(
            target_empty_pub.revocation_reason.as_deref(),
            Some("Moving")
        );
        assert_eq!(
            target_empty_pub
                .replacement
                .as_ref()
                .map(|r| r.write_url.as_str()),
            Some("https://next.example/sync.php")
        );

        let mut target_same_case = base_ep.clone();
        target_same_case.drop_pub = format!(" {} ", "bb".repeat(32));
        apply_probe_result_fields(&mut target_same_case, &probed);
        assert_eq!(target_same_case.drop_pub, "BB".repeat(32));

        let mut target_pinned = base_ep;
        apply_probe_result_fields(&mut target_pinned, &probed);
        assert_eq!(target_pinned.drop_pub, "aa".repeat(32));
        assert_eq!(target_pinned.slot_id.as_deref(), Some("slot-target"));
    }

    #[tokio::test]
    async fn test_probe_contact_syncs_tracks_own_sync_reachability_in_discover() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let base_dir = TempDirGuard(temp_test_dir("probe_own_sync_reachability"));
        let password = "TestPassword123!";
        let state = create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let write_url = format!("http://127.0.0.1:{}/sync.php/", port);
        let read_url = format!("http://127.0.0.1:{}/d", port);
        let admin_drop_pub = crate::test_support::test_ed25519_pub_hex(0x42);

        let own_admin = crate::state::StoredSyncAdmin {
            descriptor: humoco_market::DropDescriptor {
                write_url,
                read_url: read_url.clone(),
                slot_id: None,
                drop_pub: admin_drop_pub.clone(),
            },
            sync_index: 0,
            data_dir: "d".to_string(),
            max_members: 50,
            max_total_storage_mb: 100,
            max_user_storage_mb: 10,
            policies: Default::default(),
            allow: vec![],
            last_members_hash: Default::default(),
            revocation: None,
        };

        {
            let mut s = state.service.lock().unwrap();
            let mut batch = crate::state::ProfileBatchCommit::new();
            batch.sync_admin(own_admin);
            batch.commit(&state, &mut s, Some(password)).unwrap();
        }

        let respond_ok = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let respond_flag = std::sync::Arc::clone(&respond_ok);
        let dp_srv = admin_drop_pub.clone();
        let ru_srv = read_url.clone();
        let server_task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                if !respond_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    // Close immediately without HTTP response to simulate offline server.
                    stream
                        .shutdown()
                        .await
                        .expect("mock socket shutdown must succeed");
                    continue;
                }
                let mut buf = [0u8; 4096];
                let n = stream
                    .read(&mut buf)
                    .await
                    .expect("mock request read must succeed");
                assert!(n > 0, "expected non-empty HTTP request");
                let body = serde_json::json!({
                    "drop_pub": dp_srv,
                    "read_url": ru_srv,
                    "register_url": null,
                    "channels": ["card", "wot", "backup", "post"]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(resp.as_bytes())
                    .await
                    .expect("mock HTTP write must succeed");
            }
        });

        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(password))
            .unwrap();

        // 1. Offline own sync + force probe marks own sync as unreachable in discover and overview.
        probe_contact_syncs_with_session(&auth.token, true, auth.pw(), &state)
            .await
            .unwrap();
        let offline_discovered = discover_available_syncs_impl(Some(password.to_string()), &state)
            .await
            .unwrap();
        assert_eq!(offline_discovered.len(), 1);
        assert_eq!(offline_discovered[0].status, "unreachable");
        assert_eq!(offline_discovered[0].descriptor.status, "unreachable");
        assert!(!offline_discovered[0].is_authorized);
        let offline_overview = crate::services::sync_engine::get_sync_overview_status_impl(
            Some(password.to_string()),
            &state,
        )
        .unwrap();
        assert_eq!(offline_overview.connected_count, 0);
        assert_eq!(offline_overview.failing_count, 1);

        // 2. Rewriting sync_admin via ProfileBatchCommit must clear stale unreachable state immediately.
        {
            let mut s = state.service.lock().unwrap();
            let refreshed_admin = crate::services::sync_engine::admin::load_stored_sync_admin_opt(
                &mut s,
                Some(password),
            )
            .unwrap()
            .unwrap();
            let mut batch = crate::state::ProfileBatchCommit::new();
            batch.sync_admin(refreshed_admin);
            batch.commit(&state, &mut s, Some(password)).unwrap();
        }
        let reset_overview = crate::services::sync_engine::get_sync_overview_status_impl(
            Some(password.to_string()),
            &state,
        )
        .unwrap();
        assert_eq!(reset_overview.connected_count, 1);
        assert_eq!(reset_overview.failing_count, 0);

        // 3. Re-probe offline, then recover server: non-force probe still clears unreachable in both discover and overview.
        probe_contact_syncs_with_session(&auth.token, true, auth.pw(), &state)
            .await
            .unwrap();
        assert_eq!(
            crate::services::sync_engine::get_sync_overview_status_impl(
                Some(password.to_string()),
                &state,
            )
            .unwrap()
            .failing_count,
            1
        );
        respond_ok.store(true, std::sync::atomic::Ordering::SeqCst);
        probe_contact_syncs_with_session(&auth.token, false, auth.pw(), &state)
            .await
            .unwrap();
        let online_discovered = discover_available_syncs_impl(Some(password.to_string()), &state)
            .await
            .unwrap();
        assert_eq!(online_discovered.len(), 1);
        assert_eq!(online_discovered[0].status, "active");
        assert_eq!(online_discovered[0].descriptor.status, "active");
        assert!(online_discovered[0].is_authorized);
        let online_overview = crate::services::sync_engine::get_sync_overview_status_impl(
            Some(password.to_string()),
            &state,
        )
        .unwrap();
        assert_eq!(online_overview.connected_count, 1);
        assert_eq!(online_overview.failing_count, 0);

        server_task.abort();
    }

    #[tokio::test]
    async fn test_probe_contact_syncs_tracks_public_sync_reachability_in_discover_and_overview() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let base_dir = TempDirGuard(temp_test_dir("probe_public_sync_reachability"));
        let password = "TestPassword123!";
        let state = create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let read_url = format!("http://127.0.0.1:{}/d", port);
        let server_drop_pub = crate::test_support::test_ed25519_pub_hex(0x43);
        let access_pub = crate::test_support::test_ed25519_pub_hex(0x44);

        let respond_ok = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let respond_flag = std::sync::Arc::clone(&respond_ok);
        let dp_srv = server_drop_pub.clone();
        let ru_srv = read_url.clone();
        let server_task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                if !respond_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    stream
                        .shutdown()
                        .await
                        .expect("mock socket shutdown must succeed");
                    continue;
                }
                let mut buf = [0u8; 4096];
                let n = stream
                    .read(&mut buf)
                    .await
                    .expect("mock request read must succeed");
                assert!(n > 0, "expected non-empty HTTP request");
                let body = serde_json::json!({
                    "drop_pub": dp_srv,
                    "read_url": ru_srv,
                    "register_url": null,
                    "channels": ["card", "wot", "backup", "post"]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(resp.as_bytes())
                    .await
                    .expect("mock HTTP write must succeed");
            }
        });

        let mut policy = {
            let mut s = state.service.lock().unwrap();
            state
                .get_or_load_security_policy(&mut s, Some(password))
                .unwrap()
        };
        policy.public_syncs = vec![crate::settings::StoredPublicSync {
            write_url: write_url.clone(),
            read_url: read_url.clone(),
            drop_pub: server_drop_pub.clone(),
            register_url: None,
            access_pubkey: access_pub,
            enabled: true,
            authorized_channels: vec!["card".to_string(), "post".to_string()],
            status: "active".to_string(),
            sunset_at: None,
            revocation_reason: None,
            replacement: None,
            ..Default::default()
        }];
        {
            let mut s = state.service.lock().unwrap();
            let mut batch = crate::state::ProfileBatchCommit::new();
            batch.security_policy(policy);
            batch.commit(&state, &mut s, Some(password)).unwrap();
        }

        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(password))
            .unwrap();

        // 1. Offline public sync + force probe marks public sync unreachable in discover and overview.
        probe_contact_syncs_with_session(&auth.token, true, auth.pw(), &state)
            .await
            .unwrap();
        let offline_discovered = discover_available_syncs_impl(Some(password.to_string()), &state)
            .await
            .unwrap();
        assert_eq!(offline_discovered.len(), 1);
        assert_eq!(offline_discovered[0].status, "unreachable");
        assert_eq!(offline_discovered[0].descriptor.status, "unreachable");
        assert!(!offline_discovered[0].is_authorized);
        let offline_overview = crate::services::sync_engine::get_sync_overview_status_impl(
            Some(password.to_string()),
            &state,
        )
        .unwrap();
        assert_eq!(offline_overview.connected_count, 0);
        assert_eq!(offline_overview.failing_count, 1);

        // 2. Server recovers: non-force probe clears unreachable state back to active.
        respond_ok.store(true, std::sync::atomic::Ordering::SeqCst);
        probe_contact_syncs_with_session(&auth.token, false, auth.pw(), &state)
            .await
            .unwrap();
        let online_discovered = discover_available_syncs_impl(Some(password.to_string()), &state)
            .await
            .unwrap();
        assert_eq!(online_discovered.len(), 1);
        assert_eq!(online_discovered[0].status, "active");
        assert_eq!(online_discovered[0].descriptor.status, "active");
        assert!(online_discovered[0].is_authorized);
        let online_overview = crate::services::sync_engine::get_sync_overview_status_impl(
            Some(password.to_string()),
            &state,
        )
        .unwrap();
        assert_eq!(online_overview.connected_count, 1);
        assert_eq!(online_overview.failing_count, 0);

        server_task.abort();
    }

    #[tokio::test]
    async fn test_probe_contact_syncs_rate_limited_429_preserves_status_and_records_cooldown() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let base_dir = TempDirGuard(temp_test_dir("probe_429_preserves_status"));
        let password = "TestPassword123!";
        let state = create_test_state(setup_test_app(
            &base_dir.0.join("bob"),
            "Bob",
            crate::test_support::BOB_PHRASE,
            password,
        ));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let read_url = format!("http://127.0.0.1:{}/d", port);
        let server_drop_pub = crate::test_support::test_ed25519_pub_hex(0x55);
        let access_pub = crate::test_support::test_ed25519_pub_hex(0x56);

        let return_429 = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let hit_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let flag = std::sync::Arc::clone(&return_429);
        let hits = std::sync::Arc::clone(&hit_count);
        let dp_srv = server_drop_pub.clone();
        let ru_srv = read_url.clone();
        let server_task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = stream
                    .read(&mut buf)
                    .await
                    .expect("mock request read must succeed");
                assert!(n > 0, "expected non-empty HTTP request");
                hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let resp = if flag.load(std::sync::atomic::Ordering::SeqCst) {
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 90\r\nContent-Length: 0\r\n\r\n"
                        .to_string()
                } else {
                    let body = serde_json::json!({
                        "drop_pub": dp_srv,
                        "read_url": ru_srv,
                        "register_url": null,
                        "channels": ["card", "wot", "backup", "post"]
                    })
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                stream
                    .write_all(resp.as_bytes())
                    .await
                    .expect("mock HTTP write must succeed");
            }
        });

        let mut policy = {
            let mut s = state.service.lock().unwrap();
            state
                .get_or_load_security_policy(&mut s, Some(password))
                .unwrap()
        };
        policy.public_syncs = vec![crate::settings::StoredPublicSync {
            write_url: write_url.clone(),
            read_url: read_url.clone(),
            drop_pub: server_drop_pub,
            register_url: None,
            access_pubkey: access_pub,
            enabled: true,
            authorized_channels: vec!["card".to_string(), "post".to_string()],
            status: "active".to_string(),
            ..Default::default()
        }];
        {
            let mut s = state.service.lock().unwrap();
            let mut batch = crate::state::ProfileBatchCommit::new();
            batch.security_policy(policy);
            batch.commit(&state, &mut s, Some(password)).unwrap();
        }

        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(password))
            .unwrap();

        // 1. Force probe hits HTTP 429 -> records cooldown and preserves active status
        probe_contact_syncs_with_session(&auth.token, true, auth.pw(), &state)
            .await
            .unwrap();
        let hits_after_429 = hit_count.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(hits_after_429, 1);
        assert!(
            state.is_origin_cooling_down(&write_url, std::time::Instant::now()),
            "HTTP 429 during ?info probe must record origin cooldown"
        );
        let discovered = discover_available_syncs_impl(Some(password.to_string()), &state)
            .await
            .unwrap();
        assert_eq!(discovered.len(), 1);
        assert_eq!(
            discovered[0].status, "active",
            "HTTP 429 rate-limit must preserve active status instead of marking unreachable"
        );

        // 2. Non-force probe while origin cools down sends zero additional HTTP requests and preserves active status
        probe_contact_syncs_with_session(&auth.token, false, auth.pw(), &state)
            .await
            .unwrap();
        assert_eq!(hit_count.load(std::sync::atomic::Ordering::SeqCst), hits_after_429);

        // 3. After rate limit clears and force probe runs, server responds 200 and remains active (positive baseline)
        return_429.store(false, std::sync::atomic::Ordering::SeqCst);
        state.clear_sync_cooldown();
        probe_contact_syncs_with_session(&auth.token, true, auth.pw(), &state)
            .await
            .unwrap();
        assert!(hit_count.load(std::sync::atomic::Ordering::SeqCst) > hits_after_429);
        server_task.abort();
    }
}
