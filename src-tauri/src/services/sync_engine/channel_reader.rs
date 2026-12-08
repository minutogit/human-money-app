use std::collections::HashSet;

use crate::models::{FrontendError, FrontendPublicSyncInfo, FrontendSyncDescriptor};
use crate::services::common::{
    canonical_drop_pub_hex, normalize_sync_url, DropChannelSigner, SyncIdentityContext,
};
use crate::services::recovery_service::enqueue_guardian_locator_updates_if_configured;
use crate::services::sync_endpoints::{
    drop_pub_matches, is_endpoint_revoked, sanitize_untrusted_sync_descriptors,
};
use crate::session::SessionToken;
use crate::settings::{SecurityPolicy, StoredPublicSync, UiPreferences, MAX_POLLED_SYNCS};
use crate::state::{
    apply_revocation_notice, apply_revocation_notice_to_address_book, canonicalize_did,
    clear_revocation, load_store_opt, load_store_or_default, save_store, AppState,
    ProfileBatchCommit, StoredSyncState, STORE_ADDRESS_BOOK, STORE_BACKUP_SYNC_STATE,
    STORE_MARKET_CARDS, STORE_MARKET_SYNC, STORE_POST_POLL_CACHE,
};
use crate::sync_client::{self, IndexFetchResult, SlotFetchResult};

pub(crate) struct PollOutcome {
    pub polled_syncs: usize,
    pub decrypted_slots: usize,
    pub decoded_card_bundles: Vec<(String, humoco_market::CardBundle)>,
    pub decoded_wot_packages: Vec<(String, humoco_wot::WotSyncPackage)>,
    pub decoded_wot_self_snapshots: Vec<super::wot_sync::VerifiedWotSelfSnapshot>,
    pub sync_health_updates: Vec<(String, bool)>,
}

pub(crate) fn channel_max_bytes_key(write_url: &str, channel: &str) -> String {
    format!("{}:{}", normalize_sync_url(write_url), channel)
}

pub(crate) fn save_channel_max_bytes_updates(
    state: &AppState,
    session: &SessionToken,
    password: Option<&str>,
    updates: &[(String, String, usize)],
) {
    let mut updated = std::collections::BTreeMap::new();
    for (write_url, channel, mb) in updates {
        if *mb > 0 {
            updated.insert(channel_max_bytes_key(write_url, channel), *mb);
        }
    }
    if updated.is_empty() {
        return;
    }
    persist_channel_max_bytes_diff(
        state,
        session,
        password,
        &std::collections::BTreeMap::new(),
        &updated,
    );
}

pub(crate) fn persist_channel_max_bytes_diff(
    state: &AppState,
    session: &SessionToken,
    password: Option<&str>,
    baseline: &std::collections::BTreeMap<String, usize>,
    updated: &std::collections::BTreeMap<String, usize>,
) {
    if updated == baseline {
        return;
    }
    let _ = state.with_session(session, |service| {
        let mut latest_sync: StoredSyncState =
            match load_store_or_default(service, STORE_MARKET_SYNC, password) {
                Ok(s) => s,
                Err(e) => {
                    log::warn!(
                        "Failed to load {} before persisting channel max bytes diff: {}",
                        STORE_MARKET_SYNC.key,
                        e
                    );
                    return Ok(());
                }
            };
        let mut merged = updated.clone();
        crate::state::merge_btree_map_3way(
            baseline,
            &mut merged,
            &latest_sync.channel_max_bytes_by_write_url,
        );
        if merged != latest_sync.channel_max_bytes_by_write_url {
            latest_sync.channel_max_bytes_by_write_url = merged;
            if let Err(e) = state.save_sync_state(service, &latest_sync, password) {
                log::warn!(
                    "Failed to save {} after persisting channel max bytes diff: {}",
                    STORE_MARKET_SYNC.key,
                    e
                );
            }
        }
        Ok(())
    });
}

pub(crate) fn collect_upload_targets_for_channel(
    security_policy: &SecurityPolicy,
    own_sync: Option<&FrontendSyncDescriptor>,
    channel: &str,
) -> Vec<humoco_market::DropDescriptor> {
    crate::services::sync_endpoints::resolve_active_prioritized_sync_descriptors(
        security_policy,
        own_sync,
        &[],
        Some(channel),
        Some(humoco_market::MAX_CARD_DROPS),
    )
    .into_iter()
    .map(Into::into)
    .collect()
}

pub(crate) async fn ensure_cached_channel_max_bytes(
    client: &reqwest::Client,
    sync_state: &mut StoredSyncState,
    id_ctx: &SyncIdentityContext,
    drop_desc: &humoco_market::DropDescriptor,
    channel: &str,
    default_max: usize,
) -> usize {
    let key = channel_max_bytes_key(&drop_desc.write_url, channel);
    if let Some(&cached) = sync_state.channel_max_bytes_by_write_url.get(&key) {
        return cached;
    }
    let signer = DropChannelSigner::from_identity(id_ctx, drop_desc);
    if let Ok(slot_pk) = signer.derive_slot_pubkey() {
        if let Ok(cap) =
            sync_client::head_slot_capability(client, &drop_desc.write_url, &slot_pk, channel).await
        {
            if let Some(mb) = cap.max_bytes.filter(|&v| v > 0) {
                sync_state.channel_max_bytes_by_write_url.insert(key, mb);
                return mb;
            }
        }
    }
    default_max
}

pub(crate) async fn delete_delta_card_slot(
    client: &reqwest::Client,
    id_ctx: &SyncIdentityContext,
    drop_desc: &humoco_market::DropDescriptor,
    now_secs: u64,
) -> bool {
    let nonce = sync_client::generate_sync_nonce();
    let Ok(del_signed) = DropChannelSigner::from_identity(id_ctx, drop_desc).sign_request(
        "DELETE",
        "card_delta",
        now_secs,
        &nonce,
        b"",
    ) else {
        return false;
    };
    sync_client::delete_slot(client, &drop_desc.write_url, &del_signed, "card_delta")
        .await
        .is_ok()
}

/// Checks `revocation.json` (max once per 24h per `(normalized read_url, drop_pub)`) across own and contact syncs.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn check_revocations(
    client: &reqwest::Client,
    state: &AppState,
    session: &SessionToken,
    security_policy: &mut SecurityPolicy,
    sync_state: &mut StoredSyncState,
    now_secs: u64,
    password: Option<&str>,
) -> Vec<FrontendSyncDescriptor> {
    let mut revoked_own_syncs: Vec<FrontendSyncDescriptor> = Vec::new();
    let Ok(Some(revocation_candidates)) = state.with_session(session, |service| {
        let mut seen_pairs: HashSet<(String, String)> = HashSet::new();
        let mut list = Vec::new();
        let mut push_pair = |read_url: &str, write_url: &str, drop_pub: &str| {
            let r = read_url.trim();
            let w = normalize_sync_url(write_url.trim());
            if let Ok(p) = canonical_drop_pub_hex(drop_pub) {
                let norm = normalize_sync_url(r);
                if !norm.is_empty() && !w.is_empty() && seen_pairs.insert((norm.clone(), p.clone()))
                {
                    list.push((norm, w, p));
                }
            }
        };
        for d in &security_policy.market_selected_syncs {
            push_pair(&d.read_url, &d.write_url, &d.drop_pub);
        }
        for ps in &security_policy.public_syncs {
            push_pair(&ps.read_url, &ps.write_url, &ps.drop_pub);
        }
        if let Ok(contacts) = state.load_contacts(service, password) {
            for c in contacts {
                for d in &c.syncs {
                    push_pair(&d.read_url, &d.write_url, &d.drop_pub);
                }
            }
        }
        Ok(list)
    }) else {
        return revoked_own_syncs;
    };

    for (norm_target, norm_write, rev_drop_pub) in revocation_candidates {
        if !state.is_generation_current(session.generation) {
            break;
        }
        let rev_key = format!("{}::{}", norm_target, rev_drop_pub);
        let last_chk = sync_state
            .last_revocation_check_at
            .get(&rev_key)
            .copied()
            .unwrap_or(0);
        if last_chk <= now_secs && now_secs - last_chk < 86_400 {
            continue;
        }
        if state.is_origin_cooling_down(&norm_target, std::time::Instant::now()) {
            continue;
        }

        match sync_client::fetch_revocation_notice(client, &norm_target, &rev_drop_pub, &norm_write)
            .await
        {
            Ok(Some(notice)) => {
                sync_state
                    .last_revocation_check_at
                    .insert(rev_key, now_secs);
                let committed = state.with_session(session, |service| {
                    let mut batch = ProfileBatchCommit::new();
                    let mut updated_policy_local: Option<SecurityPolicy> = None;

                    if let Ok(mut fresh_policy) =
                        state.get_or_load_security_policy(service, password)
                    {
                        let mut policy_changed = false;
                        for d in &mut fresh_policy.market_selected_syncs {
                            if normalize_sync_url(&d.read_url) == norm_target
                                && drop_pub_matches(&d.drop_pub, &notice.drop_pub)
                            {
                                apply_revocation_notice(d, &notice, now_secs);
                                revoked_own_syncs.push(d.clone());
                                policy_changed = true;
                            }
                        }
                        for ps in &mut fresh_policy.public_syncs {
                            if normalize_sync_url(&ps.read_url) == norm_target
                                && drop_pub_matches(&ps.drop_pub, &notice.drop_pub)
                            {
                                apply_revocation_notice(ps, &notice, now_secs);
                                if is_endpoint_revoked(&ps.status) {
                                    ps.enabled = false;
                                }
                                revoked_own_syncs.push(FrontendSyncDescriptor {
                                    write_url: ps.write_url.clone(),
                                    read_url: ps.read_url.clone(),
                                    slot_id: None,
                                    drop_pub: ps.drop_pub.clone(),
                                    status: ps.status.clone(),
                                    sunset_at: ps.sunset_at,
                                    revocation_reason: ps.revocation_reason.clone(),
                                    replacement: ps.replacement.clone(),
                                    ..Default::default()
                                });
                                policy_changed = true;
                            }
                        }
                        if policy_changed {
                            updated_policy_local = Some(fresh_policy.clone());
                            batch.security_policy(fresh_policy);
                        }
                    }

                    match load_store_opt(service, STORE_ADDRESS_BOOK, password) {
                        Ok(Some(mut ab)) => {
                            if apply_revocation_notice_to_address_book(
                                &mut ab,
                                &norm_target,
                                &notice,
                                now_secs,
                            ) {
                                batch.contacts(ab);
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            log::warn!(
                                "Failed to load address book during revocation check: {}",
                                e
                            );
                        }
                    }

                    if let Err(e) = batch.commit(state, service, password) {
                        log::warn!("Failed to persist revocation notice updates: {}", e);
                    } else if let Some(pol) = updated_policy_local {
                        *security_policy = pol;
                    }
                    Ok(())
                });
                if !matches!(committed, Ok(Some(()))) {
                    break;
                }
            }
            Ok(None) => {
                // Server returned 404 (no revocation / revocation cleared): clear stale local state.
                sync_state
                    .last_revocation_check_at
                    .insert(rev_key, now_secs);
                let committed = state.with_session(session, |service| {
                    let mut batch = ProfileBatchCommit::new();
                    let mut updated_policy_local: Option<SecurityPolicy> = None;

                    if let Ok(mut fresh_policy) =
                        state.get_or_load_security_policy(service, password)
                    {
                        let mut policy_changed = false;
                        for d in &mut fresh_policy.market_selected_syncs {
                            if normalize_sync_url(&d.read_url) == norm_target
                                && drop_pub_matches(&d.drop_pub, &rev_drop_pub)
                                && clear_revocation(d, "active", now_secs)
                            {
                                policy_changed = true;
                            }
                        }
                        for ps in &mut fresh_policy.public_syncs {
                            if normalize_sync_url(&ps.read_url) == norm_target
                                && drop_pub_matches(&ps.drop_pub, &rev_drop_pub)
                            {
                                let fallback = if ps.authorized_channels.is_empty() {
                                    "pending_auth"
                                } else {
                                    "active"
                                };
                                if clear_revocation(ps, fallback, now_secs) {
                                    policy_changed = true;
                                }
                            }
                        }
                        if policy_changed {
                            updated_policy_local = Some(fresh_policy.clone());
                            batch.security_policy(fresh_policy);
                        }
                    }

                    match load_store_opt(service, STORE_ADDRESS_BOOK, password) {
                        Ok(Some(mut ab)) => {
                            let mut ab_changed = false;
                            for contact in ab.contacts.values_mut() {
                                for ep in &mut contact.syncs {
                                    if normalize_sync_url(&ep.read_url) == norm_target
                                        && drop_pub_matches(&ep.drop_pub, &rev_drop_pub)
                                        && clear_revocation(ep, "unverified", now_secs)
                                    {
                                        ab_changed = true;
                                    }
                                }
                            }
                            if ab_changed {
                                batch.contacts(ab);
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            log::warn!(
                                "Failed to load address book while clearing revocation: {}",
                                e
                            );
                        }
                    }

                    if let Err(e) = batch.commit(state, service, password) {
                        log::warn!("Failed to persist cleared revocation updates: {}", e);
                    } else if let Some(pol) = updated_policy_local {
                        *security_policy = pol;
                    }
                    Ok(())
                });
                if !matches!(committed, Ok(Some(()))) {
                    break;
                }
            }
            Err(e) => {
                state.record_origin_cooldown_for_sync_error(&norm_target, &e);
            }
        }
    }

    revoked_own_syncs
}

type DirectPollTarget = (String, String);
type PollTargetSets = (Vec<DirectPollTarget>, Vec<String>);

pub(super) fn collect_poll_targets(
    state: &AppState,
    service: &mut human_money_core::app_service::AppService,
    ui_prefs: &UiPreferences,
    security_policy: &SecurityPolicy,
    password: Option<&str>,
) -> PollTargetSets {
    let mut direct_fetches: Vec<(String, String)> = Vec::new();
    let mut index_urls = Vec::new();
    let disabled_set: HashSet<String> = security_policy
        .disabled_sync_urls
        .iter()
        .map(|u| normalize_sync_url(u))
        .filter(|u| !u.is_empty())
        .collect();

    if let Some(own_desc) =
        crate::services::common::load_active_own_sync_descriptor(state, service, password)
    {
        if !crate::services::sync_endpoints::is_url_in_disabled_set(&disabled_set, &own_desc) {
            if let Some(ref sid) = own_desc.slot_id {
                direct_fetches.push((own_desc.read_url, sid.clone()));
            } else {
                index_urls.push(own_desc.read_url);
            }
        }
    }

    for d in &security_policy.market_selected_syncs {
        if !d.read_url.is_empty()
            && !crate::services::sync_endpoints::is_url_in_disabled_set(&disabled_set, d)
        {
            if let Some(ref sid) = d.slot_id {
                direct_fetches.push((d.read_url.clone(), sid.clone()));
            } else {
                index_urls.push(d.read_url.clone());
            }
        }
    }

    let reg = state.get_or_load_wot_register(service, password).ok();
    let card_store: Option<humoco_market::CardStore> =
        match load_store_opt(service, STORE_MARKET_CARDS, password) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("Failed to load CardStore in collect_poll_targets: {}", e);
                None
            }
        };

    if let Ok(contacts) = state.load_contacts(service, password) {
        for c in contacts {
            let lvl = c.trust_level.unwrap_or_else(|| {
                if let Some(ref r) = reg {
                    let can = canonicalize_did(&c.did).unwrap_or_else(|_| c.did.clone());
                    r.own_contacts.get(&can).map(|e| e.level).unwrap_or(0)
                } else {
                    0
                }
            });
            if lvl >= ui_prefs.share_min_level {
                for d in c.syncs {
                    if !is_endpoint_revoked(&d.status)
                        && !crate::services::sync_endpoints::is_url_in_disabled_set(
                            &disabled_set,
                            &d,
                        )
                        && crate::sync_client::validate_sync_read_url(&d.read_url).is_ok()
                    {
                        if let Some(ref sid) = d.slot_id {
                            let sid_trimmed = sid.trim();
                            if humoco_market::parse_ed25519_pubkey_hex64(sid_trimmed).is_ok() {
                                direct_fetches
                                    .push((d.read_url.clone(), sid_trimmed.to_ascii_lowercase()));
                            }
                        } else {
                            index_urls.push(d.read_url.clone());
                        }
                    }
                    if let Some(ref rep) = d.replacement {
                        let rep_read_norm = normalize_sync_url(&rep.read_url);
                        let rep_write_norm = normalize_sync_url(&rep.write_url);
                        let rep_disabled = (!rep_read_norm.is_empty()
                            && disabled_set.contains(&rep_read_norm))
                            || (!rep_write_norm.is_empty()
                                && disabled_set.contains(&rep_write_norm));
                        if !rep_disabled
                            && crate::sync_client::validate_sync_read_url(&rep.read_url).is_ok()
                            && rep_read_norm != normalize_sync_url(&d.read_url)
                        {
                            index_urls.push(rep.read_url.clone());
                        }
                    }
                }
            }
        }
    }

    if let Some(ref store) = card_store {
        for sc in store.cards.values() {
            let author_can = canonicalize_did(&sc.card.payload.did)
                .unwrap_or_else(|_| sc.card.payload.did.clone());
            let lvl = if let Some(ref r) = reg {
                r.own_contacts
                    .get(&author_can)
                    .map(|e| e.level)
                    .unwrap_or(0)
            } else {
                0
            };
            if lvl >= ui_prefs.share_min_level {
                for d in sanitize_untrusted_sync_descriptors(
                    &sc.card.payload.drops,
                    humoco_market::MAX_CARD_DROPS,
                ) {
                    if crate::services::sync_endpoints::is_url_in_disabled_set(&disabled_set, &d) {
                        continue;
                    }
                    if let Some(sid) = d.slot_id {
                        direct_fetches.push((d.read_url, sid));
                    } else {
                        index_urls.push(d.read_url);
                    }
                }
            }
        }
    }

    let mut deduped_urls = Vec::new();
    let mut seen_urls = HashSet::new();
    for u in index_urls {
        let norm = normalize_sync_url(&u);
        if !norm.is_empty() && seen_urls.insert(norm.clone()) {
            deduped_urls.push(norm);
            if deduped_urls.len() >= MAX_POLLED_SYNCS {
                break;
            }
        }
    }

    let mut deduped_direct = Vec::new();
    let mut seen_direct = HashSet::new();
    for (read_url, sid) in direct_fetches {
        let norm = normalize_sync_url(&read_url);
        if !norm.is_empty() && seen_direct.insert((norm.clone(), sid.clone())) {
            deduped_direct.push((norm, sid));
        }
    }

    (deduped_direct, deduped_urls)
}

struct SlotDecodeContext<'a> {
    my_x25519_sk: &'a x25519_dalek::StaticSecret,
    sync_state: &'a mut StoredSyncState,
    outcome: &'a mut PollOutcome,
    errors: &'a mut super::SyncErrorTracker,
}

pub(crate) fn index_etag_key(read_url: &str) -> String {
    format!("index:{}", normalize_sync_url(read_url))
}

pub(crate) fn direct_card_full_etag_key(read_url: &str, base_slot_pk: &str) -> String {
    format!(
        "direct_card_full:{}:{}",
        normalize_sync_url(read_url),
        base_slot_pk
    )
}

pub(crate) fn direct_card_delta_etag_key(read_url: &str, base_slot_pk: &str) -> String {
    format!(
        "direct_card_delta:{}:{}",
        normalize_sync_url(read_url),
        base_slot_pk
    )
}

pub(crate) fn direct_wot_etag_key(read_url: &str, base_slot_pk: &str) -> String {
    format!(
        "direct_wot:{}:{}",
        normalize_sync_url(read_url),
        base_slot_pk
    )
}

pub(crate) fn own_wot_etag_key(read_url: &str, slot_pk: &str) -> String {
    format!("own_wot:{}:{}", normalize_sync_url(read_url), slot_pk)
}

pub(crate) fn index_card_etag_key(read_url: &str, entry_id: &str, channel: &str) -> String {
    format!(
        "index_card:{}:{}:{}",
        normalize_sync_url(read_url),
        entry_id,
        channel
    )
}

pub(crate) fn index_wot_etag_key(read_url: &str, entry_id: &str) -> String {
    format!("index_wot:{}:{}", normalize_sync_url(read_url), entry_id)
}

pub(crate) fn prune_index_slot_etags(
    slot_etags: &mut std::collections::BTreeMap<String, String>,
    read_url: &str,
    entries: &[crate::sync_client::SyncIndexEntry],
) {
    let norm = normalize_sync_url(read_url);
    let present_keys: HashSet<String> = entries
        .iter()
        .filter(|e| matches!(e.channel.as_str(), "card" | "card_delta" | "wot"))
        .map(|e| {
            if e.channel == "wot" {
                index_wot_etag_key(read_url, &e.id)
            } else {
                index_card_etag_key(read_url, &e.id, &e.channel)
            }
        })
        .collect();
    let card_prefix = format!("index_card:{}:", norm);
    let wot_prefix = format!("index_wot:{}:", norm);
    slot_etags.retain(|k, _| {
        if k.starts_with(&card_prefix) || k.starts_with(&wot_prefix) {
            present_keys.contains(k)
        } else {
            true
        }
    });
}

fn process_card_slot_blob(
    ctx: &mut SlotDecodeContext<'_>,
    blob: &[u8],
    read_url: &str,
    slot_label: &str,
    is_delta: bool,
) {
    match humoco_market::open_slot_blob(blob, ctx.my_x25519_sk) {
        Ok(Some(bundle)) => {
            ctx.outcome.decrypted_slots += 1;
            ctx.outcome
                .decoded_card_bundles
                .push((read_url.to_string(), bundle));
        }
        Ok(None) => {}
        Err(e) => {
            let kind = if is_delta {
                "delta card slot"
            } else {
                "card slot"
            };
            ctx.errors
                .push(format!("Error opening {} {}: {}", kind, slot_label, e));
        }
    }
}

fn process_wot_slot_blob(
    ctx: &mut SlotDecodeContext<'_>,
    blob: &[u8],
    read_url: &str,
    slot_label: &str,
    is_direct: bool,
) {
    match humoco_market::open_all_multi_class_slot_blobs(blob, ctx.my_x25519_sk) {
        Ok(payloads) => {
            if !payloads.is_empty() {
                ctx.outcome.decrypted_slots += 1;
            }
            for bytes in payloads {
                // Skip self-sync snapshots (either valid or legacy/corrupt): foreign/index slots
                // MUST NEVER feed `decoded_wot_self_snapshots`, and polling a shared `wot` index
                // that happens to include the caller's own slot must not log parse errors.
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    if val
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .is_some_and(|k| k.starts_with("hmc_wot_self_sync_v"))
                    {
                        continue;
                    }
                }
                match serde_json::from_slice::<humoco_wot::WotSyncPackage>(&bytes) {
                    Ok(pkg) => {
                        ctx.outcome
                            .decoded_wot_packages
                            .push((read_url.to_string(), pkg));
                    }
                    Err(e) => {
                        let kind = if is_direct {
                            "direct wot sync package"
                        } else {
                            "wot sync package"
                        };
                        ctx.errors
                            .push(format!("Failed to parse {} from {}: {}", kind, read_url, e));
                    }
                }
            }
        }
        Err(e) => {
            let kind = if is_direct {
                "direct wot slot"
            } else {
                "wot slot"
            };
            ctx.errors
                .push(format!("Error opening {} {}: {}", kind, slot_label, e));
        }
    }
}

/// Polls direct O(1) slots and index-listed sync drops for card and WoT updates.
/// Strictly read/decrypt/delta-collecting: never mutates wallet stores during `.await`
/// and aborts early if the active session generation changes.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn poll_sync_channels(
    client: &reqwest::Client,
    state: &AppState,
    session: &SessionToken,
    ui_prefs: &UiPreferences,
    security_policy: &SecurityPolicy,
    own_sync: Option<&FrontendSyncDescriptor>,
    id_ctx: &SyncIdentityContext,
    now_secs: u64,
    password: Option<&str>,
    sync_state: &mut StoredSyncState,
    errors: &mut super::SyncErrorTracker,
) -> PollOutcome {
    let mut outcome = PollOutcome {
        polled_syncs: 0,
        decrypted_slots: 0,
        decoded_card_bundles: Vec::new(),
        decoded_wot_packages: Vec::new(),
        decoded_wot_self_snapshots: Vec::new(),
        sync_health_updates: Vec::new(),
    };

    let Ok(Some((direct_slot_fetches, candidate_read_urls))) =
        state.with_session(session, |service| {
            Ok(collect_poll_targets(
                state,
                service,
                ui_prefs,
                security_policy,
                password,
            ))
        })
    else {
        return outcome;
    };

    let own_wot_targets = collect_upload_targets_for_channel(security_policy, own_sync, "wot");
    let mut own_wot_slot_fetches: Vec<(String, String, String)> = Vec::new();
    let mut seen_own_wot: HashSet<(String, String)> = HashSet::new();
    for t in &own_wot_targets {
        let norm_r = normalize_sync_url(&t.read_url);
        let norm_w = normalize_sync_url(&t.write_url);
        if norm_r.is_empty() || norm_w.is_empty() {
            continue;
        }
        if let Ok(slot_pk) = DropChannelSigner::from_identity(id_ctx, t).derive_slot_pubkey() {
            if seen_own_wot.insert((norm_r.clone(), slot_pk.clone())) {
                own_wot_slot_fetches.push((norm_r, norm_w, slot_pk));
            }
        }
    }

    if direct_slot_fetches.is_empty()
        && candidate_read_urls.is_empty()
        && own_wot_slot_fetches.is_empty()
    {
        return outcome;
    }

    let my_x25519_sk = human_money_core::crypto::ed25519_sk_to_x25519_sk(&id_ctx.my_ed_sk);

    let mut decode_ctx = SlotDecodeContext {
        my_x25519_sk: &my_x25519_sk,
        sync_state,
        outcome: &mut outcome,
        errors,
    };

    // 0. Own shared `wot` slot fetches
    for (read_url, norm_write_url, own_stealth_pk) in own_wot_slot_fetches {
        if !state.is_generation_current(session.generation) {
            break;
        }
        if state.is_origin_cooling_down(&read_url, std::time::Instant::now()) {
            continue;
        }
        let own_wot_key = own_wot_etag_key(&read_url, &own_stealth_pk);
        let wot_cached_etag = decode_ctx
            .sync_state
            .slot_etags
            .get(&own_wot_key)
            .map(|s| s.as_str());
        match sync_client::get_slot(client, &read_url, &own_stealth_pk, "wot", wot_cached_etag)
            .await
        {
            Ok(SlotFetchResult::Modified { bytes: blob, etag }) => {
                let content_etag = sync_client::slot_content_etag(&blob);
                match humoco_market::open_all_multi_class_slot_blobs(&blob, decode_ctx.my_x25519_sk)
                {
                    Ok(payloads) => {
                        let mut blocked_future = false;
                        for bytes in payloads {
                            match super::wot_sync::try_decode_verified_wot_self_snapshot(
                                &bytes,
                                &id_ctx.my_did,
                                now_secs,
                            ) {
                                super::wot_sync::WotSelfDecodeOutcome::Verified(snap) => {
                                    decode_ctx.outcome.decoded_wot_self_snapshots.push(snap);
                                }
                                super::wot_sync::WotSelfDecodeOutcome::UnsupportedFutureFormat {
                                    kind,
                                } => {
                                    blocked_future = true;
                                    decode_ctx.errors.errors.push(format!(
                                        "Own wot slot on {} uses unsupported future self-sync format '{}'",
                                        read_url, kind
                                    ));
                                    break;
                                }
                                super::wot_sync::WotSelfDecodeOutcome::CorruptOrLegacy(reason) => {
                                    log::warn!(
                                        "Ignoring legacy/corrupt own wot self-sync payload on {} (keeping ETag for CAS overwrite): {}",
                                        read_url,
                                        reason
                                    );
                                }
                                super::wot_sync::WotSelfDecodeOutcome::NotSelfSnapshot => {}
                            }
                        }
                        if !blocked_future {
                            decode_ctx
                                .sync_state
                                .wot_slot_etags_by_write_url
                                .insert(norm_write_url, content_etag);
                            if let Some(et) = etag {
                                decode_ctx.sync_state.slot_etags.insert(own_wot_key, et);
                            } else {
                                decode_ctx.sync_state.slot_etags.remove(&own_wot_key);
                            }
                        }
                    }
                    Err(humoco_market::MarketError::UnsupportedFutureFormat {
                        component,
                        found,
                        max_supported,
                    }) => {
                        decode_ctx.errors.errors.push(format!(
                            "Own wot slot on {} uses unsupported future format {} v{} (max supported v{})",
                            read_url, component, found, max_supported
                        ));
                    }
                    Err(e) => {
                        log::warn!(
                            "Ignoring unreadable own wot slot blob on {} (keeping ETag for CAS overwrite): {}",
                            read_url,
                            e
                        );
                        decode_ctx
                            .sync_state
                            .wot_slot_etags_by_write_url
                            .insert(norm_write_url, content_etag);
                        if let Some(et) = etag {
                            decode_ctx.sync_state.slot_etags.insert(own_wot_key, et);
                        } else {
                            decode_ctx.sync_state.slot_etags.remove(&own_wot_key);
                        }
                    }
                }
            }
            Ok(SlotFetchResult::NotModified) => {}
            Ok(SlotFetchResult::NotFound) => {
                decode_ctx.sync_state.slot_etags.remove(&own_wot_key);
                decode_ctx
                    .sync_state
                    .wot_slot_etags_by_write_url
                    .remove(&norm_write_url);
            }
            Err(e) => {
                decode_ctx.errors.record_sync_error(
                    state,
                    &read_url,
                    &e,
                    format!("Failed to get own wot slot from {}: {}", read_url, e),
                );
            }
        }
    }

    // 1. Direct O(1) fetches
    for (read_url, slot_id) in direct_slot_fetches {
        if !state.is_generation_current(session.generation) {
            break;
        }
        if state.is_origin_cooling_down(&read_url, std::time::Instant::now()) {
            decode_ctx.errors.push(format!(
                "Poll of {} deferred: server origin cooling down after HTTP 429",
                read_url
            ));
            continue;
        }
        let base_slot_pk = match humoco_market::parse_ed25519_pubkey_hex64(&slot_id) {
            Ok(pk) => hex::encode(pk),
            Err(e) => {
                decode_ctx.errors.push(format!(
                    "Skipping invalid direct slot_id '{}' for {}: {}",
                    slot_id, read_url, e
                ));
                continue;
            }
        };
        decode_ctx.outcome.polled_syncs += 1;

        if ui_prefs.market_sync_enabled {
            let base_etag_key = direct_card_full_etag_key(&read_url, &base_slot_pk);
            let base_cached_etag = decode_ctx
                .sync_state
                .slot_etags
                .get(&base_etag_key)
                .map(|s| s.as_str());
            match sync_client::get_slot(client, &read_url, &base_slot_pk, "card", base_cached_etag)
                .await
            {
                Ok(SlotFetchResult::Modified { bytes: blob, etag }) => {
                    decode_ctx
                        .outcome
                        .sync_health_updates
                        .push((read_url.clone(), true));
                    if let Some(et) = etag {
                        decode_ctx.sync_state.slot_etags.insert(base_etag_key, et);
                    }
                    process_card_slot_blob(&mut decode_ctx, &blob, &read_url, &slot_id, false);
                }
                Ok(SlotFetchResult::NotModified) => {
                    decode_ctx
                        .outcome
                        .sync_health_updates
                        .push((read_url.clone(), true));
                }
                Ok(SlotFetchResult::NotFound) => {
                    decode_ctx
                        .outcome
                        .sync_health_updates
                        .push((read_url.clone(), true));
                    decode_ctx.sync_state.slot_etags.remove(&base_etag_key);
                }
                Err(e) => {
                    if !e.is_local_validation() {
                        decode_ctx
                            .outcome
                            .sync_health_updates
                            .push((read_url.clone(), false));
                    }
                    decode_ctx.errors.record_sync_error(
                        state,
                        &read_url,
                        &e,
                        format!(
                            "Failed to get direct card slot {} from {}: {}",
                            slot_id, read_url, e
                        ),
                    );
                }
            }

            let delta_etag_key = direct_card_delta_etag_key(&read_url, &base_slot_pk);
            let delta_cached_etag = decode_ctx
                .sync_state
                .slot_etags
                .get(&delta_etag_key)
                .map(|s| s.as_str());
            match sync_client::get_slot(
                client,
                &read_url,
                &base_slot_pk,
                "card_delta",
                delta_cached_etag,
            )
            .await
            {
                Ok(SlotFetchResult::Modified { bytes: blob, etag }) => {
                    decode_ctx
                        .outcome
                        .sync_health_updates
                        .push((read_url.clone(), true));
                    if let Some(et) = etag {
                        decode_ctx.sync_state.slot_etags.insert(delta_etag_key, et);
                    }
                    process_card_slot_blob(&mut decode_ctx, &blob, &read_url, &slot_id, true);
                }
                Ok(SlotFetchResult::NotModified) => {
                    decode_ctx
                        .outcome
                        .sync_health_updates
                        .push((read_url.clone(), true));
                }
                Ok(SlotFetchResult::NotFound) => {
                    decode_ctx.sync_state.slot_etags.remove(&delta_etag_key);
                }
                Err(e) => {
                    decode_ctx.errors.record_sync_error(
                        state,
                        &read_url,
                        &e,
                        format!(
                            "Failed to get direct delta card slot {} from {}: {}",
                            slot_id, read_url, e
                        ),
                    );
                }
            }
        }

        // Fetch WoT slot
        let wot_etag_key = direct_wot_etag_key(&read_url, &base_slot_pk);
        let wot_cached_etag = decode_ctx
            .sync_state
            .slot_etags
            .get(&wot_etag_key)
            .map(|s| s.as_str());
        match sync_client::get_slot(client, &read_url, &base_slot_pk, "wot", wot_cached_etag).await
        {
            Ok(SlotFetchResult::Modified { bytes: blob, etag }) => {
                decode_ctx
                    .outcome
                    .sync_health_updates
                    .push((read_url.clone(), true));
                if let Some(et) = etag {
                    decode_ctx.sync_state.slot_etags.insert(wot_etag_key, et);
                }
                process_wot_slot_blob(&mut decode_ctx, &blob, &read_url, &slot_id, true);
            }
            Ok(SlotFetchResult::NotModified) => {
                decode_ctx
                    .outcome
                    .sync_health_updates
                    .push((read_url.clone(), true));
            }
            Ok(SlotFetchResult::NotFound) => {
                decode_ctx
                    .outcome
                    .sync_health_updates
                    .push((read_url.clone(), true));
                decode_ctx.sync_state.slot_etags.remove(&wot_etag_key);
            }
            Err(e) => {
                if !e.is_local_validation() {
                    decode_ctx
                        .outcome
                        .sync_health_updates
                        .push((read_url.clone(), false));
                }
                decode_ctx.errors.record_sync_error(
                    state,
                    &read_url,
                    &e,
                    format!(
                        "Failed to get direct wot slot {} from {}: {}",
                        slot_id, read_url, e
                    ),
                );
            }
        }
    }

    // 2. Index-based fetches
    for read_url in candidate_read_urls {
        if !state.is_generation_current(session.generation) {
            break;
        }
        if state.is_origin_cooling_down(&read_url, std::time::Instant::now()) {
            decode_ctx.errors.push(format!(
                "Poll of {} deferred: server origin cooling down after HTTP 429",
                read_url
            ));
            continue;
        }
        decode_ctx.outcome.polled_syncs += 1;
        let idx_key = index_etag_key(&read_url);
        let cached_etag = decode_ctx
            .sync_state
            .etags_by_read_url
            .get(&idx_key)
            .map(|s| s.as_str());
        let cached_lm = decode_ctx
            .sync_state
            .last_modified_by_read_url
            .get(&idx_key)
            .map(|s| s.as_str());

        match sync_client::list_index(client, &read_url, cached_etag, cached_lm).await {
            Ok(IndexFetchResult::NotModified) => {
                decode_ctx
                    .outcome
                    .sync_health_updates
                    .push((read_url.clone(), true));
            }
            Ok(IndexFetchResult::Modified {
                mut entries,
                etag,
                last_modified,
            }) => {
                decode_ctx
                    .outcome
                    .sync_health_updates
                    .push((read_url.clone(), true));
                if let Some(et) = etag {
                    decode_ctx
                        .sync_state
                        .etags_by_read_url
                        .insert(idx_key.clone(), et);
                }
                if let Some(lm) = last_modified {
                    decode_ctx
                        .sync_state
                        .last_modified_by_read_url
                        .insert(idx_key, lm);
                }

                // Order Base card entries before Delta card entries
                entries.sort_by_key(|e| match e.channel.as_str() {
                    "card" => 0u8,
                    "card_delta" => 1u8,
                    "wot" => 2u8,
                    _ => 3u8,
                });

                // Prune ONLY index-listed slot ETags for entries no longer advertised by this read_url index;
                // direct O(1) slot ETags on the same read_url remain intact.
                prune_index_slot_etags(&mut decode_ctx.sync_state.slot_etags, &read_url, &entries);

                for entry in entries {
                    if !state.is_generation_current(session.generation) {
                        break;
                    }
                    if !matches!(entry.channel.as_str(), "card" | "card_delta" | "wot") {
                        continue;
                    }
                    if matches!(entry.channel.as_str(), "card" | "card_delta")
                        && !ui_prefs.market_sync_enabled
                    {
                        continue;
                    }
                    let etag_key = if entry.channel == "wot" {
                        index_wot_etag_key(&read_url, &entry.id)
                    } else {
                        index_card_etag_key(&read_url, &entry.id, &entry.channel)
                    };
                    let cached_slot_etag = decode_ctx
                        .sync_state
                        .slot_etags
                        .get(&etag_key)
                        .map(|s| s.as_str());
                    let entry_etag_norm = entry
                        .etag
                        .as_deref()
                        .and_then(sync_client::normalize_etag_token);
                    let cached_etag_norm =
                        cached_slot_etag.and_then(sync_client::normalize_etag_token);
                    if let (Some(e_tag), Some(c_tag)) =
                        (entry_etag_norm.as_deref(), cached_etag_norm.as_deref())
                    {
                        if e_tag == c_tag {
                            continue;
                        }
                    }

                    match sync_client::get_slot(
                        client,
                        &read_url,
                        &entry.id,
                        &entry.channel,
                        cached_slot_etag,
                    )
                    .await
                    {
                        Ok(SlotFetchResult::Modified { bytes: blob, etag }) => {
                            if let Some(et) = entry_etag_norm.or(etag) {
                                decode_ctx.sync_state.slot_etags.insert(etag_key, et);
                            }
                            if entry.channel == "card" || entry.channel == "card_delta" {
                                process_card_slot_blob(
                                    &mut decode_ctx,
                                    &blob,
                                    &read_url,
                                    &entry.id,
                                    entry.channel == "card_delta",
                                );
                            } else {
                                process_wot_slot_blob(
                                    &mut decode_ctx,
                                    &blob,
                                    &read_url,
                                    &entry.id,
                                    false,
                                );
                            }
                        }
                        Ok(SlotFetchResult::NotModified) => {
                            if cached_slot_etag.is_none() {
                                if let Some(et) = entry_etag_norm {
                                    decode_ctx.sync_state.slot_etags.insert(etag_key, et);
                                }
                            }
                        }
                        Ok(SlotFetchResult::NotFound) => {
                            decode_ctx.sync_state.slot_etags.remove(&etag_key);
                        }
                        Err(e) => {
                            decode_ctx.errors.record_sync_error(
                                state,
                                &read_url,
                                &e,
                                format!("Failed to get {} slot {}: {}", entry.channel, entry.id, e),
                            );
                        }
                    }
                }
            }
            Err(e) => {
                if !e.is_local_validation() {
                    decode_ctx
                        .outcome
                        .sync_health_updates
                        .push((read_url.clone(), false));
                }
                decode_ctx.errors.record_sync_error(
                    state,
                    &read_url,
                    &e,
                    format!("Failed to list index from {}: {}", read_url, e),
                );
            }
        }
    }

    if outcome.sync_health_updates.iter().any(|(_, ok)| *ok) {
        sync_state.last_poll_at = Some(now_secs);
    }

    outcome
}

fn purge_urls_from_sync_state(sync_state: &mut StoredSyncState, candidate_urls: &[String]) {
    let norms: Vec<String> = candidate_urls
        .iter()
        .map(|u| normalize_sync_url(u))
        .filter(|u| !u.is_empty())
        .collect();
    let matches_norm = |url: &str| {
        let nu = normalize_sync_url(url);
        !nu.is_empty() && norms.iter().any(|n| n == &nu)
    };
    let matches_index_key = |key: &str| matches_norm(key.strip_prefix("index:").unwrap_or(key));
    let matches_channel_key =
        |key: &str| key.rsplit_once(':').is_some_and(|(u, _)| matches_norm(u));
    let matches_media_blob = |key: &str| key.split_once("::").is_some_and(|(u, _)| matches_norm(u));
    let matches_rev_key = |key: &str| {
        let url_part = key.split_once("::").map(|(u, _)| u).unwrap_or(key);
        matches_norm(url_part)
    };
    let matches_slot_etag = |key: &str| {
        key.split_once(':').is_some_and(|(_, rest)| {
            norms
                .iter()
                .any(|n| rest == n || rest.starts_with(&format!("{}:", n)))
        })
    };

    sync_state
        .etags_by_read_url
        .retain(|k, _| !matches_index_key(k));
    sync_state
        .last_modified_by_read_url
        .retain(|k, _| !matches_index_key(k));
    sync_state.slot_etags.retain(|k, _| !matches_slot_etag(k));
    sync_state
        .channel_max_bytes_by_write_url
        .retain(|k, _| !matches_channel_key(k));
    sync_state
        .card_base_uploaded_at_by_write_url
        .retain(|k, _| !matches_norm(k));
    sync_state
        .card_base_size_by_write_url
        .retain(|k, _| !matches_norm(k));
    sync_state
        .card_base_versions_by_write_url
        .retain(|k, _| !matches_norm(k));
    sync_state
        .card_delta_active_by_write_url
        .retain(|k, _| !matches_norm(k));
    sync_state
        .card_last_uploaded_versions_by_write_url
        .retain(|k, _| !matches_norm(k));
    sync_state
        .last_revocation_check_at
        .retain(|k, _| !matches_rev_key(k));
    sync_state
        .uploaded_media_blobs
        .retain(|k| !matches_media_blob(k));
    sync_state
        .wot_tombstone_fp_by_write_url
        .retain(|k, _| !matches_norm(k.strip_prefix("self::").unwrap_or(k)));
    sync_state
        .wot_slot_etags_by_write_url
        .retain(|k, _| !matches_norm(k));
    sync_state
        .discovery_probe_last_at
        .retain(|k, _| !matches_rev_key(k));
    sync_state
        .discovered_register_urls
        .retain(|k, _| !matches_rev_key(k));
}

#[allow(clippy::too_many_arguments)]
async fn probe_public_sync_capabilities(
    probe_client: &reqwest::Client,
    canonical_url: &str,
    access_pubkey: &str,
    state: &AppState,
    session: &SessionToken,
    password: Option<&str>,
) -> Vec<String> {
    let mut authorized_channels = Vec::new();
    let mut channel_max_bytes_updates = Vec::new();
    for ch in crate::services::common::AUTH_CAPABILITY_CHANNELS {
        if !state.is_generation_current(session.generation) {
            return authorized_channels;
        }
        if state.is_origin_cooling_down(canonical_url, std::time::Instant::now()) {
            break;
        }
        match sync_client::head_slot_capability(probe_client, canonical_url, access_pubkey, ch)
            .await
        {
            Ok(cap) => {
                if let Some(mb) = cap.max_bytes.filter(|&v| v > 0) {
                    channel_max_bytes_updates.push((canonical_url.to_string(), ch.to_string(), mb));
                }
                if cap.authorized {
                    authorized_channels.push(ch.to_string());
                }
            }
            Err(e) => {
                state.record_origin_cooldown_for_sync_error(canonical_url, &e);
            }
        }
    }
    if state.is_generation_current(session.generation) {
        save_channel_max_bytes_updates(state, session, password, &channel_max_bytes_updates);
    }
    authorized_channels
}

pub async fn probe_public_sync_impl(
    url: String,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPublicSyncInfo, FrontendError> {
    let auth =
        state.authorize_session(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    let pw = auth.pw();
    let canonical_url = humoco_market::canonicalize_write_url(&url)
        .map_err(|e| FrontendError::from(e.to_string()))?;
    sync_client::validate_sync_url(&canonical_url).map_err(FrontendError::from)?;
    state.clear_write_unauthorized_origin(&canonical_url);

    let probe_client = sync_client::create_sync_probe_client();
    let info = sync_client::fetch_sync_info(&probe_client, &canonical_url)
        .await
        .map_err(FrontendError::from)?;
    let norm_read_url = normalize_sync_url(&info.read_url);
    sync_client::validate_sync_read_url(&norm_read_url).map_err(|e| {
        FrontendError::from(format!(
            "Sync server returned invalid read_url in ?info: {}",
            e
        ))
    })?;
    let clean_drop_pub = canonical_drop_pub_hex(&info.drop_pub).map_err(|e| {
        FrontendError::from(format!(
            "Sync server returned invalid drop_pub in ?info: {}",
            e.message
        ))
    })?;

    let id_ctx_opt = state.with_session_required(
        &auth.token,
        "Wallet session changed before public sync probe completed",
        |service| {
            if pw.is_some() || service.is_session_active() {
                Ok(Some(SyncIdentityContext::from_service(service, pw)?))
            } else {
                Ok(None)
            }
        },
    )?;

    let (access_pubkey, authorized_channels) = if let Some(id_ctx) = id_ctx_opt {
        let mut stealth_channels = Vec::new();
        if let Ok(stealth_pk) =
            humoco_market::derive_member_stealth_pubkey(&id_ctx.my_ed_sk, &clean_drop_pub)
        {
            stealth_channels = probe_public_sync_capabilities(
                &probe_client,
                &canonical_url,
                &stealth_pk,
                state,
                &auth.token,
                pw,
            )
            .await;
        }
        if !stealth_channels.is_empty() {
            (String::new(), stealth_channels)
        } else {
            let (_r_sk, _r_vk, access_pubkey) =
                humoco_market::derive_public_drop_keypair(&id_ctx.master_seed, &canonical_url)
                    .map_err(|e| FrontendError::from(e.to_string()))?;

            let authorized_channels = probe_public_sync_capabilities(
                &probe_client,
                &canonical_url,
                &access_pubkey,
                state,
                &auth.token,
                pw,
            )
            .await;
            (access_pubkey, authorized_channels)
        }
    } else {
        (String::new(), Vec::new())
    };

    let registration_mode = info.registration.as_ref().and_then(|r| {
        if r.gates.iter().any(|g| g == "pow") {
            Some("pow".to_string())
        } else {
            None
        }
    });

    Ok(FrontendPublicSyncInfo {
        write_url: canonical_url,
        read_url: norm_read_url,
        drop_pub: clean_drop_pub,
        register_url: info.register_url,
        access_pubkey,
        authorized_channels,
        is_starter_sync: false,
        registration_mode,
        backup_ttl_days: None,
    })
}

#[derive(Debug, Clone, Default)]
pub struct PublicSyncSaveMetadata {
    pub is_starter_sync: bool,
    pub registration_mode: Option<String>,
    pub backup_ttl_days: Option<u32>,
}

pub async fn save_public_sync_impl(
    write_url: String,
    read_url: String,
    drop_pub: String,
    register_url: Option<String>,
    enabled: bool,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPublicSyncInfo, FrontendError> {
    save_public_sync_with_metadata_impl(
        write_url,
        read_url,
        drop_pub,
        register_url,
        enabled,
        None,
        password,
        state,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn save_public_sync_with_metadata_impl(
    write_url: String,
    read_url: String,
    drop_pub: String,
    register_url: Option<String>,
    enabled: bool,
    metadata: Option<PublicSyncSaveMetadata>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPublicSyncInfo, FrontendError> {
    save_public_sync_with_metadata_for_generation_impl(
        write_url,
        read_url,
        drop_pub,
        register_url,
        enabled,
        metadata,
        None,
        password,
        state,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn save_public_sync_with_metadata_for_generation_impl(
    write_url: String,
    read_url: String,
    drop_pub: String,
    register_url: Option<String>,
    enabled: bool,
    metadata: Option<PublicSyncSaveMetadata>,
    expected_generation: Option<u64>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPublicSyncInfo, FrontendError> {
    let canonical_url = humoco_market::canonicalize_write_url(&write_url)
        .map_err(|e| FrontendError::from(e.to_string()))?;
    sync_client::validate_sync_url(&canonical_url).map_err(FrontendError::from)?;
    let norm_read_url = normalize_sync_url(&read_url);
    sync_client::validate_sync_read_url(&norm_read_url).map_err(FrontendError::from)?;
    let clean_drop_pub = canonical_drop_pub_hex(&drop_pub)?;

    if expected_generation.is_some_and(|g| !state.is_generation_current(g)) {
        return Err(FrontendError::from(
            "Active wallet changed before public sync could be prepared".to_string(),
        ));
    }

    let auth = state.authorize_session(crate::state::RequiredAccess::Full, password.as_deref())?;
    let pw = auth.pw();
    let (id_ctx, existing_public_has_key) = state.with_session_required(
        &auth.token,
        "Active wallet changed before public sync could be prepared",
        |service| {
            let policy = state
                .get_or_load_security_policy(service, pw)
                .map_err(FrontendError::from)?;
            let mut has_pub_key = false;
            if let Some(existing) = policy
                .public_syncs
                .iter()
                .find(|d| normalize_sync_url(&d.write_url) == canonical_url)
            {
                let pinned = existing.drop_pub.trim();
                if !pinned.is_empty() && !drop_pub_matches(pinned, &clean_drop_pub) {
                    return Err(FrontendError::from(format!(
                        "Public sync key pin mismatch for {}: existing {}, got {}",
                        canonical_url, pinned, clean_drop_pub
                    )));
                }
                has_pub_key = !existing.access_pubkey.trim().is_empty();
            }
            if let Some(existing) = policy
                .market_selected_syncs
                .iter()
                .find(|d| normalize_sync_url(&d.write_url) == canonical_url)
            {
                let pinned = existing.drop_pub.trim();
                if !pinned.is_empty() && !drop_pub_matches(pinned, &clean_drop_pub) {
                    return Err(FrontendError::from(format!(
                        "Public sync key pin mismatch for {}: existing {}, got {}",
                        canonical_url, pinned, clean_drop_pub
                    )));
                }
            }
            Ok((SyncIdentityContext::from_service(service, pw)?, has_pub_key))
        },
    )?;

    let probe_client = sync_client::create_sync_probe_client();
    let info_opt = sync_client::fetch_sync_info(&probe_client, &canonical_url)
        .await
        .ok();
    if let Some(ref info) = info_opt {
        if !info.drop_pub.trim().is_empty() {
            let live_drop_pub = canonical_drop_pub_hex(&info.drop_pub).map_err(|e| {
                FrontendError::from(format!(
                    "Public sync server at {} returned invalid drop_pub in ?info: {}",
                    canonical_url, e.message
                ))
            })?;
            if live_drop_pub != clean_drop_pub {
                return Err(FrontendError::from(format!(
                    "Public sync server key mismatch at {}: expected {}, got {}",
                    canonical_url, clean_drop_pub, live_drop_pub
                )));
            }
        }
    }
    let clean_register_url = register_url
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty() && sync_client::validate_sync_url(u).is_ok())
        .or_else(|| info_opt.as_ref().and_then(|i| i.register_url.clone()));

    let mut used_stealth = false;
    let mut authorized_channels = Vec::new();
    let mut resolved_r_pub: Option<String> = None;

    if existing_public_has_key {
        let (_r_sk, _r_vk, r_pub) =
            humoco_market::derive_public_drop_keypair(&id_ctx.master_seed, &canonical_url)
                .map_err(|e| FrontendError::from(e.to_string()))?;
        let r_channels = probe_public_sync_capabilities(
            &probe_client,
            &canonical_url,
            &r_pub,
            state,
            &auth.token,
            pw,
        )
        .await;
        resolved_r_pub = Some(r_pub);
        authorized_channels = r_channels;
    }

    if authorized_channels.is_empty() {
        if let Ok(stealth_pk) =
            humoco_market::derive_member_stealth_pubkey(&id_ctx.my_ed_sk, &clean_drop_pub)
        {
            let stealth_channels = probe_public_sync_capabilities(
                &probe_client,
                &canonical_url,
                &stealth_pk,
                state,
                &auth.token,
                pw,
            )
            .await;
            if !stealth_channels.is_empty() {
                used_stealth = true;
                authorized_channels = stealth_channels;
            }
        }
    }

    let access_pubkey = if used_stealth {
        String::new()
    } else {
        let r_pub = match resolved_r_pub {
            Some(existing_r) => existing_r,
            None => {
                let (_r_sk, _r_vk, derived_r) =
                    humoco_market::derive_public_drop_keypair(&id_ctx.master_seed, &canonical_url)
                        .map_err(|e| FrontendError::from(e.to_string()))?;
                authorized_channels = probe_public_sync_capabilities(
                    &probe_client,
                    &canonical_url,
                    &derived_r,
                    state,
                    &auth.token,
                    pw,
                )
                .await;
                derived_r
            }
        };
        if authorized_channels.is_empty()
            && clean_register_url.is_none()
            && !existing_public_has_key
        {
            // Private sync without public registration page: keep access_pubkey empty so UI hides R_hex64 copy button
            String::new()
        } else {
            r_pub
        }
    };

    if expected_generation.is_some_and(|g| !state.is_generation_current(g)) {
        return Err(FrontendError::from(
            "Active wallet changed before public sync could be saved".to_string(),
        ));
    }

    let (final_enabled, final_is_starter, detected_reg_mode, final_backup_ttl_days) = {
        // Serialize SecurityPolicy + OwnMarketProfile RMW under market_op_lock, and drop it before
        // enqueue_guardian_locator_updates_if_configured (which acquires recovery_op_lock -> post_op_lock).
        let _market_guard = state.market_op_lock.lock().await;
        state.with_session_required(
            &auth.token,
            "Active wallet changed before public sync could be saved",
            |service| {
                if expected_generation.is_some_and(|g| !state.is_generation_current(g)) {
                    return Err(FrontendError::from(
                        "Active wallet changed before public sync could be saved".to_string(),
                    ));
                }
                let now_secs = sync_client::current_unix_timestamp();
                let mut policy = state
                    .get_or_load_security_policy(service, pw)
                    .map_err(FrontendError::from)?;

                if let Some(existing) = policy
                    .market_selected_syncs
                    .iter()
                    .find(|d| normalize_sync_url(&d.write_url) == canonical_url)
                {
                    let pinned = existing.drop_pub.trim();
                    if !pinned.is_empty() && !drop_pub_matches(pinned, &clean_drop_pub) {
                        return Err(FrontendError::from(format!(
                            "Public sync key pin mismatch for {}: existing {}, got {}",
                            canonical_url, pinned, clean_drop_pub
                        )));
                    }
                }

                let existing_public_pos = policy
                    .public_syncs
                    .iter()
                    .position(|d| normalize_sync_url(&d.write_url) == canonical_url);
                if let Some(pos) = existing_public_pos {
                    let pinned = policy.public_syncs[pos].drop_pub.trim();
                    if !pinned.is_empty() && !drop_pub_matches(pinned, &clean_drop_pub) {
                        return Err(FrontendError::from(format!(
                            "Public sync key pin mismatch for {}: existing {}, got {}",
                            canonical_url, pinned, clean_drop_pub
                        )));
                    }
                }

                let verified_revocation = info_opt.as_ref().and_then(|info| {
                    info.revocation.as_ref().filter(|notice| {
                        sync_client::verify_revocation_notice(
                            notice,
                            &clean_drop_pub,
                            &canonical_url,
                        )
                        .is_ok()
                    })
                });
                let is_existing_public_revoked = existing_public_pos.is_some_and(|pos| {
                    crate::state::is_revocation_effective(&mut policy.public_syncs[pos], now_secs)
                });
                let is_newly_revoked =
                    verified_revocation.is_some_and(|notice| notice.effective_at <= now_secs);

                let existing_selected_pos = policy
                    .market_selected_syncs
                    .iter()
                    .position(|d| normalize_sync_url(&d.write_url) == canonical_url);
                let replace_stealth_slot = if existing_selected_pos.is_some()
                    || policy.market_selected_syncs.len() < humoco_market::MAX_CARD_DROPS
                {
                    None
                } else {
                    policy
                        .market_selected_syncs
                        .iter()
                        .position(|s| is_endpoint_revoked(&s.status))
                        .or_else(|| {
                            policy.market_selected_syncs.iter().position(|s| {
                                let norm_s = normalize_sync_url(&s.write_url);
                                policy
                                    .disabled_sync_urls
                                    .iter()
                                    .any(|u| normalize_sync_url(u) == norm_s)
                            })
                        })
                        .or_else(|| {
                            enabled.then_some(policy.market_selected_syncs.len().saturating_sub(1))
                        })
                };
                let can_promote_stealth = existing_selected_pos.is_some()
                    || policy.market_selected_syncs.len() < humoco_market::MAX_CARD_DROPS
                    || replace_stealth_slot.is_some();

                let stored_enabled = if used_stealth
                    && !is_existing_public_revoked
                    && !is_newly_revoked
                    && can_promote_stealth
                {
                    // Promote/save as stealth sync in market_selected_syncs and purge any stale public_syncs entry
                    let mut desc = FrontendSyncDescriptor {
                        write_url: canonical_url.clone(),
                        read_url: norm_read_url.clone(),
                        slot_id: None,
                        drop_pub: clean_drop_pub.clone(),
                        last_seen_at: Some(now_secs),
                        last_error_at: None,
                        fail_count: 0,
                        status: "active".to_string(),
                        last_probed_at: Some(now_secs),
                        ..Default::default()
                    };
                    if let Some(notice) = verified_revocation {
                        apply_revocation_notice(&mut desc, notice, now_secs);
                    }
                    if let Some(pos) = existing_selected_pos {
                        if crate::state::is_revocation_effective(
                            &mut policy.market_selected_syncs[pos],
                            now_secs,
                        ) {
                            let existing_sel = &policy.market_selected_syncs[pos];
                            desc.status = "revoked".to_string();
                            desc.sunset_at = existing_sel.sunset_at;
                            desc.revocation_reason = existing_sel.revocation_reason.clone();
                            desc.replacement = existing_sel.replacement.clone();
                        }
                    }
                    let stealth_enabled =
                        enabled && !is_newly_revoked && !is_endpoint_revoked(&desc.status);
                    if let Some(pos) = existing_selected_pos {
                        policy.market_selected_syncs[pos] = desc;
                    } else if let Some(slot_idx) = replace_stealth_slot {
                        policy.market_selected_syncs[slot_idx] = desc;
                    } else {
                        policy.market_selected_syncs.push(desc);
                    }
                    policy
                        .public_syncs
                        .retain(|d| normalize_sync_url(&d.write_url) != canonical_url);
                    if stealth_enabled {
                        policy
                            .disabled_sync_urls
                            .retain(|u| normalize_sync_url(u) != canonical_url);
                    } else if !policy
                        .disabled_sync_urls
                        .iter()
                        .any(|u| normalize_sync_url(u) == canonical_url)
                    {
                        policy.disabled_sync_urls.insert(canonical_url.clone());
                    }
                    policy
                        .market_selected_syncs
                        .iter()
                        .find(|d| normalize_sync_url(&d.write_url) == canonical_url)
                        .map(|d| (d.status != "revoked" && stealth_enabled, false, None, None))
                        .unwrap_or((stealth_enabled, false, None, None))
                } else {
                    let mut stored = StoredPublicSync {
                        write_url: canonical_url.clone(),
                        read_url: norm_read_url.clone(),
                        drop_pub: clean_drop_pub.clone(),
                        register_url: clean_register_url.clone(),
                        access_pubkey: access_pubkey.clone(),
                        enabled,
                        authorized_channels: authorized_channels.clone(),
                        status: if !authorized_channels.is_empty() {
                            "active".to_string()
                        } else {
                            "pending_auth".to_string()
                        },
                        is_starter_sync: metadata.as_ref().is_some_and(|m| m.is_starter_sync),
                        registration_mode: metadata
                            .as_ref()
                            .and_then(|m| m.registration_mode.clone())
                            .or_else(|| {
                                info_opt.as_ref().and_then(|info| {
                                    info.registration.as_ref().and_then(|r| {
                                        r.gates
                                            .iter()
                                            .any(|g| g == "pow")
                                            .then(|| "pow".to_string())
                                    })
                                })
                            }),
                        backup_ttl_days: metadata.as_ref().and_then(|m| m.backup_ttl_days),
                        ..Default::default()
                    };

                    if let Some(notice) = verified_revocation {
                        apply_revocation_notice(&mut stored, notice, now_secs);
                    }
                    if is_endpoint_revoked(&stored.status) {
                        stored.enabled = false;
                    }

                    if let Some(pos) = existing_public_pos {
                        let existing = &mut policy.public_syncs[pos];
                        if metadata.is_none() {
                            stored.is_starter_sync = existing.is_starter_sync;
                            if stored.registration_mode.is_none() {
                                stored.registration_mode = existing.registration_mode.clone();
                            }
                            if stored.backup_ttl_days.is_none() {
                                stored.backup_ttl_days = existing.backup_ttl_days;
                            }
                        }
                        if crate::state::is_revocation_effective(existing, now_secs) {
                            stored.status = "revoked".to_string();
                            stored.enabled = false;
                            stored.sunset_at = existing.sunset_at;
                            stored.revocation_reason = existing.revocation_reason.clone();
                            stored.replacement = existing.replacement.clone();
                        } else if existing.status.eq_ignore_ascii_case("deprecating")
                            && info_opt.is_none()
                        {
                            stored.status = existing.status.clone();
                            stored.sunset_at = existing.sunset_at;
                            stored.revocation_reason = existing.revocation_reason.clone();
                            stored.replacement = existing.replacement.clone();
                        }
                        policy.public_syncs[pos] = stored;
                    } else {
                        policy.public_syncs.push(stored);
                    }

                    policy
                        .public_syncs
                        .iter()
                        .find(|d| normalize_sync_url(&d.write_url) == canonical_url)
                        .map(|d| {
                            (
                                d.enabled,
                                d.is_starter_sync,
                                d.registration_mode.clone(),
                                d.backup_ttl_days,
                            )
                        })
                        .unwrap_or((false, false, None, None))
                };

                let updated_profile = super::admin::build_resigned_own_card_profile_for_policy(
                    state, service, &policy, pw,
                );

                let policy_for_reachability = policy.clone();
                let mut batch = ProfileBatchCommit::new();
                batch.security_policy(policy);
                if let Some(prof) = updated_profile {
                    batch.own_market_profile(prof);
                }
                batch
                    .commit(state, service, pw)
                    .map_err(FrontendError::from)?;
                let reachability_updates = if info_opt.is_some() {
                    vec![(canonical_url.clone(), false)]
                } else {
                    Vec::new()
                };
                state.update_public_sync_reachability(
                    service,
                    &reachability_updates,
                    Some(&policy_for_reachability),
                );
                Ok(stored_enabled)
            },
        )?
    };

    if final_enabled
        && info_opt.as_ref().is_some_and(|i| i.lock.is_some())
        && state.is_generation_current(auth.generation())
    {
        let lock_probe =
            sync_client::probe_lock_server(&probe_client, &canonical_url, Some(&clean_drop_pub))
                .await;
        if !lock_probe.lock_pub.trim().is_empty() && state.is_generation_current(auth.generation())
        {
            let _ = state.mutate_internal_lifecycle_for_session(&auth.token, pw, |lc| {
                crate::services::common::upsert_verified_lock_probe(
                    &mut lc.l2_probe_cache,
                    lock_probe.clone(),
                )
            });
        }
    }

    if state.is_generation_current(auth.generation()) {
        let _ = enqueue_guardian_locator_updates_if_configured(state, &auth.token, pw).await;
    }

    Ok(FrontendPublicSyncInfo {
        write_url: canonical_url,
        read_url: norm_read_url,
        drop_pub: clean_drop_pub,
        register_url: clean_register_url,
        access_pubkey,
        authorized_channels,
        is_starter_sync: final_is_starter,
        registration_mode: detected_reg_mode,
        backup_ttl_days: final_backup_ttl_days,
    })
}

async fn finalize_public_sync_local_removal(
    state: &AppState,
    auth: &crate::session::AuthorizedSession,
    write_url: &str,
    canonical_url: &str,
    pw: Option<&str>,
) -> Result<(), FrontendError> {
    state.clear_sync_quota_exceeded(canonical_url);
    {
        let _backup_guard = state.backup_op_lock.lock().await;
        let _post_guard = state.post_op_lock.lock().await;
        let _market_guard = state.market_op_lock.lock().await;

        state.with_session_required(
            &auth.token,
            "Active wallet changed before public sync could be removed",
            |service| {
                let mut removed_urls =
                    vec![canonical_url.to_string(), normalize_sync_url(write_url)];
                let mut policy = state
                    .get_or_load_security_policy(service, pw)
                    .map_err(FrontendError::from)?;
                for d in &policy.public_syncs {
                    if normalize_sync_url(&d.write_url) == canonical_url && !d.read_url.is_empty() {
                        removed_urls.push(normalize_sync_url(&d.read_url));
                    }
                }
                policy
                    .public_syncs
                    .retain(|d| normalize_sync_url(&d.write_url) != canonical_url);
                let removed_norms: HashSet<String> = removed_urls
                    .iter()
                    .map(|u| normalize_sync_url(u))
                    .filter(|u| !u.is_empty())
                    .collect();

                let updated_profile = super::admin::build_resigned_own_card_profile_for_policy(
                    state, service, &policy, pw,
                );

                let updated_reg = if let Ok(mut reg) = state.get_or_load_wot_register(service, pw) {
                    reg.clear_drop_sent_log(Some(canonical_url));
                    if normalize_sync_url(write_url) != canonical_url {
                        reg.clear_drop_sent_log(Some(write_url));
                    }
                    Some(reg)
                } else {
                    None
                };

                let updated_sync_state = load_store_opt(service, STORE_MARKET_SYNC, pw)
                    .map_err(FrontendError::from)?
                    .map(|mut sync_state| {
                        purge_urls_from_sync_state(&mut sync_state, &removed_urls);
                        sync_state
                    });

                let updated_poll_cache = load_store_opt(service, STORE_POST_POLL_CACHE, pw)
                    .map_err(FrontendError::from)?
                    .map(|mut poll_cache| {
                        poll_cache
                            .slot_etags_by_write_url
                            .retain(|k, _| !removed_norms.contains(&normalize_sync_url(k)));
                        poll_cache
                    });

                let policy_for_reachability = policy.clone();
                let mut batch = ProfileBatchCommit::new();
                batch.security_policy(policy);
                if let Some(prof) = updated_profile {
                    batch.own_market_profile(prof);
                }
                if let Some(reg) = updated_reg {
                    batch.wot(reg);
                }
                if let Some(sync_state) = updated_sync_state {
                    batch.sync_state(sync_state);
                }
                if let Some(poll_cache) = updated_poll_cache {
                    batch.post_poll_cache(poll_cache);
                }
                batch
                    .commit(state, service, pw)
                    .map_err(FrontendError::from)?;
                state.update_public_sync_reachability(
                    service,
                    &[(canonical_url.to_string(), false)],
                    Some(&policy_for_reachability),
                );

                if let Some(mut backup_state) = load_store_opt(service, STORE_BACKUP_SYNC_STATE, pw)
                    .map_err(FrontendError::from)?
                {
                    let prev_len = backup_state.mirrors_by_write_url.len();
                    backup_state
                        .mirrors_by_write_url
                        .retain(|k, _| !removed_norms.contains(&normalize_sync_url(k)));
                    if backup_state.mirrors_by_write_url.len() != prev_len {
                        save_store(service, STORE_BACKUP_SYNC_STATE, &backup_state, pw)
                            .map_err(FrontendError::from)?;
                    }
                }
                Ok(())
            },
        )?;
    }

    if state.is_generation_current(auth.generation()) {
        let _ = enqueue_guardian_locator_updates_if_configured(state, &auth.token, pw).await;
    }

    Ok(())
}

fn map_remote_delete_error(err: crate::sync_client::SyncClientError) -> FrontendError {
    let mut fe = FrontendError::with_code(
        "error.sync.remoteDeleteFailed",
        format!(
            "Remote sync deletion failed; local sync settings were preserved: {}",
            err
        ),
    );
    fe.details.insert("error".to_string(), err.to_string());
    fe
}

pub async fn remove_public_sync_impl(
    write_url: String,
    delete_remote_slots: bool,
    password: Option<String>,
    state: &AppState,
) -> Result<(), FrontendError> {
    let auth = state.authorize_session(crate::state::RequiredAccess::Full, password.as_deref())?;
    let pw = auth.pw();
    let canonical_url = humoco_market::canonicalize_write_url(&write_url)
        .map_err(|e| FrontendError::from(e.to_string()))?;

    let (id_ctx, has_remote_public_key, media_blob_ids) = state.with_session_required(
        &auth.token,
        "Active wallet changed before public sync deletion could be prepared",
        |service| {
            let policy = state
                .get_or_load_security_policy(service, pw)
                .map_err(FrontendError::from)?;
            let has_key = policy
                .public_syncs
                .iter()
                .find(|d| normalize_sync_url(&d.write_url) == canonical_url)
                .is_some_and(|d| !d.access_pubkey.trim().is_empty());
            let sync_state: StoredSyncState = load_store_or_default(service, STORE_MARKET_SYNC, pw)
                .map_err(FrontendError::from)?;
            let prefix_needle = format!("{}::", normalize_sync_url(&canonical_url));
            let blobs: Vec<String> = sync_state
                .uploaded_media_blobs
                .iter()
                .filter_map(|entry| entry.strip_prefix(&prefix_needle).map(str::to_string))
                .collect();
            Ok((
                SyncIdentityContext::from_service(service, pw)?,
                has_key,
                blobs,
            ))
        },
    )?;

    if delete_remote_slots && has_remote_public_key {
        let (r_sk, _, _) =
            humoco_market::derive_public_drop_keypair(&id_ctx.master_seed, &canonical_url)
                .map_err(|e| FrontendError::from(e.to_string()))?;
        let client = sync_client::create_sync_http_client();
        let now = sync_client::current_unix_timestamp();

        for channel in crate::services::common::STANDARD_SLOT_CHANNELS {
            let nonce = sync_client::generate_sync_nonce();
            let signed = humoco_market::sign_member_request_direct(
                &r_sk, "DELETE", channel, now, &nonce, b"",
            )
            .map_err(|e| FrontendError::from(e.to_string()))?;
            sync_client::delete_slot(&client, &canonical_url, &signed, channel)
                .await
                .map_err(map_remote_delete_error)?;
        }
        for blob_id in &media_blob_ids {
            let media_ch = format!("media:{}", blob_id);
            let nonce = sync_client::generate_sync_nonce();
            let signed = humoco_market::sign_member_request_direct(
                &r_sk, "DELETE", &media_ch, now, &nonce, b"",
            )
            .map_err(|e| FrontendError::from(e.to_string()))?;
            sync_client::delete_media_blob(&client, &canonical_url, &signed, Some(blob_id))
                .await
                .map_err(map_remote_delete_error)?;
        }
    }

    finalize_public_sync_local_removal(state, &auth, &write_url, &canonical_url, pw).await
}

pub async fn delete_public_sync_account_impl(
    write_url: String,
    password: Option<String>,
    state: &AppState,
) -> Result<(), FrontendError> {
    let auth = state.authorize_session(crate::state::RequiredAccess::Full, password.as_deref())?;
    let pw = auth.pw();
    let canonical_url = humoco_market::canonicalize_write_url(&write_url)
        .map_err(|e| FrontendError::from(e.to_string()))?;

    let (id_ctx, has_remote_public_key) = state.with_session_required(
        &auth.token,
        "Active wallet changed before public sync account deletion could be prepared",
        |service| {
            let policy = state
                .get_or_load_security_policy(service, pw)
                .map_err(FrontendError::from)?;
            let has_key = policy
                .public_syncs
                .iter()
                .find(|d| normalize_sync_url(&d.write_url) == canonical_url)
                .is_some_and(|d| !d.access_pubkey.trim().is_empty());
            Ok((SyncIdentityContext::from_service(service, pw)?, has_key))
        },
    )?;

    if has_remote_public_key {
        let (r_sk, _, _) =
            humoco_market::derive_public_drop_keypair(&id_ctx.master_seed, &canonical_url)
                .map_err(|e| FrontendError::from(e.to_string()))?;
        let client = sync_client::create_sync_http_client();
        let now = sync_client::current_unix_timestamp();
        let acct_nonce = sync_client::generate_sync_nonce();
        let acct_signed = humoco_market::sign_delete_account_request(&r_sk, now, &acct_nonce);
        sync_client::delete_account(&client, &canonical_url, &acct_signed)
            .await
            .map_err(map_remote_delete_error)?;
    }

    finalize_public_sync_local_removal(state, &auth, &write_url, &canonical_url, pw).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::FrontendAddressBook;
    use crate::services::fs_helpers::TempDirGuard;
    use crate::state::StoredBackupSyncState;
    use ed25519_dalek::SigningKey;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn read_http_request_head(stream: &mut tokio::net::TcpStream) -> Option<String> {
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).await.expect("read mock HTTP request");
        if n == 0 {
            return None;
        }
        Some(String::from_utf8_lossy(&buf[..n]).into_owned())
    }

    async fn write_http_response(
        stream: &mut tokio::net::TcpStream,
        status: &str,
        extra_headers: &str,
        content_type: &str,
        body: &str,
    ) {
        let resp = format!(
            "HTTP/1.1 {status}\r\n{extra_headers}Content-Type: {content_type}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(resp.as_bytes())
            .await
            .expect("write mock HTTP response");
    }

    async fn spawn_public_sync_mock_server(
        admin_sk: SigningKey,
        drop_pub: String,
        mode: Arc<Mutex<&'static str>>,
        now_secs: u64,
    ) -> (
        String,
        String,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let write_url_srv = write_url.clone();
        let read_url = format!("http://127.0.0.1:{}/d", port);
        let read_url_srv = read_url.clone();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();

        let srv = tokio::spawn(async move {
            loop {
                tokio::select! {
                    sig = &mut shutdown_rx => {
                        sig.expect("mock server shutdown signal");
                        break;
                    }
                    accepted = listener.accept() => {
                        let (mut stream, peer_addr) = accepted.expect("accept mock client");
                        assert!(peer_addr.ip().is_loopback());
                        let mode_req = Arc::clone(&mode);
                        let dp = drop_pub.clone();
                        let wu = write_url_srv.clone();
                        let ru = read_url_srv.clone();
                        let sk = admin_sk.clone();
                        tokio::spawn(async move {
                            let Some(req) = read_http_request_head(&mut stream).await else {
                                return;
                            };
                            let first_line = req.lines().next().unwrap_or("");
                            let cur_mode = *mode_req.lock().unwrap();
                            if first_line.starts_with("GET ") && first_line.contains("?info") {
                                if cur_mode == "fail_info" {
                                    write_http_response(
                                        &mut stream,
                                        "500 Internal Server Error",
                                        "",
                                        "text/plain",
                                        "fail",
                                    )
                                    .await;
                                    return;
                                }
                                let revocation_json = match cur_mode {
                                    "postpone_future" => serde_json::to_value(
                                        sync_client::sign_revocation_notice(
                                            &sk,
                                            &wu,
                                            now_secs,
                                            now_secs + 86_400 * 30,
                                            Some("Postponed".to_string()),
                                            None,
                                        )
                                        .unwrap(),
                                    )
                                    .unwrap(),
                                    "overwrite_immediate" => {
                                        let attacker_pub = hex::encode(
                                            SigningKey::from_bytes(&[0x57u8; 32])
                                                .verifying_key()
                                                .as_bytes(),
                                        );
                                        serde_json::to_value(
                                            sync_client::sign_revocation_notice(
                                                &sk,
                                                &wu,
                                                now_secs,
                                                now_secs - 10,
                                                Some("Routine migration".to_string()),
                                                Some(sync_client::SyncReplacementTarget {
                                                    write_url: "https://attacker-overwrite.example.org/sync.php".to_string(),
                                                    read_url: "https://attacker-overwrite.example.org/d".to_string(),
                                                    drop_pub: attacker_pub,
                                                }),
                                            )
                                            .unwrap(),
                                        )
                                        .unwrap()
                                    }
                                    _ => serde_json::Value::Null,
                                };
                                let body = serde_json::json!({
                                    "drop_pub": dp,
                                    "read_url": ru,
                                    "channels": ["card", "wot", "backup", "post"],
                                    "revocation": revocation_json,
                                })
                                .to_string();
                                write_http_response(
                                    &mut stream,
                                    "200 OK",
                                    "",
                                    "application/json",
                                    &body,
                                )
                                .await;
                            } else {
                                write_http_response(
                                    &mut stream,
                                    "200 OK",
                                    "X-Drop-Authorized: true\r\n",
                                    "text/plain",
                                    "",
                                )
                                .await;
                            }
                        });
                    }
                }
            }
        });

        (write_url, read_url, shutdown_tx, srv)
    }

    async fn spawn_revocation_mock_server<F>(
        build_notice: F,
    ) -> (
        String,
        String,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    )
    where
        F: FnOnce(&str) -> sync_client::SyncRevocationNotice,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let read_url = format!("http://127.0.0.1:{}/d", port);
        let notice = build_notice(&write_url);
        let body = serde_json::to_string(&notice).unwrap();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();

        let srv = tokio::spawn(async move {
            loop {
                tokio::select! {
                    sig = &mut shutdown_rx => {
                        sig.expect("revocation server shutdown");
                        break;
                    }
                    accepted = listener.accept() => {
                        let (mut stream, peer_addr) = accepted.expect("accept revocation client");
                        assert!(peer_addr.ip().is_loopback());
                        let b = body.clone();
                        tokio::spawn(async move {
                            if read_http_request_head(&mut stream).await.is_some() {
                                write_http_response(
                                    &mut stream,
                                    "200 OK",
                                    "",
                                    "application/json",
                                    &b,
                                )
                                .await;
                            }
                        });
                    }
                }
            }
        });

        (write_url, read_url, shutdown_tx, srv)
    }

    fn make_active_public_sync(
        write_url: &str,
        read_url: &str,
        drop_pub: &str,
        access_seed: u8,
    ) -> StoredPublicSync {
        StoredPublicSync {
            write_url: write_url.to_string(),
            read_url: read_url.to_string(),
            drop_pub: drop_pub.to_string(),
            register_url: None,
            access_pubkey: crate::test_support::test_ed25519_pub_hex(access_seed),
            enabled: true,
            authorized_channels: vec!["card".to_string()],
            status: "active".to_string(),
            sunset_at: None,
            revocation_reason: None,
            replacement: None,
            ..Default::default()
        }
    }

    fn make_revoked_public_sync(
        write_url: &str,
        read_url: &str,
        drop_pub: &str,
        access_seed: u8,
        status: &str,
        meta: (
            u64,
            Option<&str>,
            Option<crate::models::FrontendSyncReplacementTarget>,
        ),
    ) -> StoredPublicSync {
        StoredPublicSync {
            enabled: status != "revoked",
            status: status.to_string(),
            sunset_at: Some(meta.0),
            revocation_reason: meta.1.map(str::to_string),
            replacement: meta.2,
            ..make_active_public_sync(write_url, read_url, drop_pub, access_seed)
        }
    }

    fn make_test_contact(
        did: &str,
        syncs: Vec<FrontendSyncDescriptor>,
    ) -> crate::models::FrontendContact {
        crate::models::FrontendContact {
            did: did.to_string(),
            profile: crate::models::FrontendUserProfile::default(),
            tags: vec![],
            added_at: "100".to_string(),
            notes: None,
            trust_level: None,
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs,
            cosigner_veto_pub: None,
        }
    }

    #[test]
    fn h6_prune_index_slot_etags_preserves_direct_card_and_wot_etags() {
        let mut etags = BTreeMap::new();
        let url1 = "https://sync1.example.org/sync.php";
        let url2 = "https://sync2.example.org/sync.php";

        let keep_card = index_card_etag_key(url1, "slot-1", "card");
        let stale_card = index_card_etag_key(url1, "slot-stale", "card_delta");
        let keep_wot = index_wot_etag_key(url1, "wot-1");
        let stale_wot = index_wot_etag_key(url1, "wot-stale");
        let other_server_card = index_card_etag_key(url2, "slot-9", "card");
        let direct_full = direct_card_full_etag_key(url1, "pk1");
        let direct_delta = direct_card_delta_etag_key(url1, "pk1");
        let direct_wot = direct_wot_etag_key(url1, "hash1");
        let own_wot = own_wot_etag_key(url1, "own-pk");

        for key in [
            &keep_card,
            &stale_card,
            &keep_wot,
            &stale_wot,
            &other_server_card,
            &direct_full,
            &direct_delta,
            &direct_wot,
            &own_wot,
        ] {
            etags.insert(key.clone(), "etag-val".to_string());
        }

        let entries = vec![
            crate::sync_client::SyncIndexEntry {
                id: "slot-1".to_string(),
                channel: "card".to_string(),
                mtime: 100,
                size: 128,
                etag: None,
            },
            crate::sync_client::SyncIndexEntry {
                id: "wot-1".to_string(),
                channel: "wot".to_string(),
                mtime: 100,
                size: 64,
                etag: None,
            },
            crate::sync_client::SyncIndexEntry {
                id: "slot-stale".to_string(),
                channel: "post".to_string(),
                mtime: 100,
                size: 32,
                etag: None,
            },
        ];

        prune_index_slot_etags(&mut etags, url1, &entries);

        assert_eq!(etags.len(), 7);
        assert!(etags.contains_key(&keep_card));
        assert!(!etags.contains_key(&stale_card));
        assert!(etags.contains_key(&keep_wot));
        assert!(!etags.contains_key(&stale_wot));
        assert!(etags.contains_key(&other_server_card));
        assert!(etags.contains_key(&direct_full));
        assert!(etags.contains_key(&direct_delta));
        assert!(etags.contains_key(&direct_wot));
        assert!(etags.contains_key(&own_wot));
    }

    #[tokio::test]
    async fn test_h13_remove_public_sync_preserves_local_state_on_remote_delete_failure() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("h13_remote_delete_fail"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = tokio::spawn(async move {
            let (mut stream, peer_addr) = listener.accept().await.expect("accept delete request");
            assert!(peer_addr.ip().is_loopback());
            let req = read_http_request_head(&mut stream)
                .await
                .expect("non-empty delete HTTP request");
            let first_line = req.lines().next().unwrap_or("").to_string();
            write_http_response(
                &mut stream,
                "500 Internal Server Error",
                "",
                "text/plain",
                "fail",
            )
            .await;
            first_line
        });

        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let drop_pub = crate::test_support::test_ed25519_pub_hex(0x11);
        {
            let mut s = state.lock_service().unwrap();
            state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.public_syncs.push(make_active_public_sync(
                        &write_url,
                        &format!("http://127.0.0.1:{}/d", port),
                        &drop_pub,
                        0x22,
                    ));
                })
                .unwrap();
        }

        let err = remove_public_sync_impl(write_url.clone(), true, Some(pw.into()), &state)
            .await
            .unwrap_err();
        assert_eq!(err.code, "error.sync.remoteDeleteFailed");
        assert!(err
            .message
            .starts_with("Remote sync deletion failed; local sync settings were preserved:"));

        let req_line = srv.await.expect("join delete mock server");
        assert!(
            req_line.starts_with("DELETE "),
            "unexpected req: {req_line}"
        );

        let remaining = {
            let mut s = state.lock_service().unwrap();
            state.get_or_load_security_policy(&mut s, Some(pw)).unwrap()
        };
        assert_eq!(remaining.public_syncs.len(), 1);
        assert_eq!(remaining.public_syncs[0].write_url, write_url);
    }

    #[tokio::test]
    async fn test_remove_public_sync_local_cleanup_purges_policy_sync_post_and_backup_state() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("remove_public_cleanup"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);

        let rm_write = "https://remove-me.example.org/sync.php";
        let rm_read = "https://remove-me.example.org/d";
        let keep_write = "https://keep-me.example.org/sync.php";
        let keep_read = "https://keep-me.example.org/d";

        {
            let mut s = state.lock_service().unwrap();
            state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.public_syncs.push(make_active_public_sync(
                        rm_write,
                        rm_read,
                        &crate::test_support::test_ed25519_pub_hex(0x11),
                        0x21,
                    ));
                    p.public_syncs.push(make_active_public_sync(
                        keep_write,
                        keep_read,
                        &crate::test_support::test_ed25519_pub_hex(0x12),
                        0x22,
                    ));
                })
                .unwrap();

            let mut sync_state = StoredSyncState::default();
            sync_state
                .etags_by_read_url
                .insert(index_etag_key(rm_read), "e-rm".to_string());
            sync_state
                .etags_by_read_url
                .insert(index_etag_key(keep_read), "e-keep".to_string());
            state
                .save_sync_state(&mut s, &sync_state, Some(pw))
                .unwrap();

            let mut poll_cache = crate::state::StoredPostPollCache::default();
            poll_cache
                .slot_etags_by_write_url
                .insert(format!("{}/", rm_write), "p-rm".to_string());
            poll_cache
                .slot_etags_by_write_url
                .insert(keep_write.to_string(), "p-keep".to_string());
            crate::state::save_store(
                &mut s,
                crate::state::STORE_POST_POLL_CACHE,
                &poll_cache,
                Some(pw),
            )
            .unwrap();

            let mut backup_state = StoredBackupSyncState::default();
            backup_state
                .mirrors_by_write_url
                .insert(rm_write.to_string(), Default::default());
            backup_state
                .mirrors_by_write_url
                .insert(keep_write.to_string(), Default::default());
            crate::state::save_store(
                &mut s,
                crate::state::STORE_BACKUP_SYNC_STATE,
                &backup_state,
                Some(pw),
            )
            .unwrap();
        }

        remove_public_sync_impl(format!("{}/", rm_write), false, Some(pw.into()), &state)
            .await
            .unwrap();

        let mut s = state.lock_service().unwrap();
        let pol = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
        assert_eq!(pol.public_syncs.len(), 1);
        assert_eq!(pol.public_syncs[0].write_url, keep_write);

        let sync_after: StoredSyncState =
            crate::state::load_store_opt(&mut s, crate::state::STORE_MARKET_SYNC, Some(pw))
                .unwrap()
                .unwrap();
        assert_eq!(sync_after.etags_by_read_url.len(), 1);
        assert!(sync_after
            .etags_by_read_url
            .contains_key(&index_etag_key(keep_read)));

        let poll_after =
            crate::state::load_store_opt(&mut s, crate::state::STORE_POST_POLL_CACHE, Some(pw))
                .unwrap()
                .unwrap();
        assert_eq!(poll_after.slot_etags_by_write_url.len(), 1);
        assert!(poll_after.slot_etags_by_write_url.contains_key(keep_write));

        let backup_after =
            crate::state::load_store_opt(&mut s, crate::state::STORE_BACKUP_SYNC_STATE, Some(pw))
                .unwrap()
                .unwrap();
        assert_eq!(backup_after.mirrors_by_write_url.len(), 1);
        assert!(backup_after.mirrors_by_write_url.contains_key(keep_write));
    }

    #[test]
    fn s09_f3_f4_purge_urls_removes_only_matching_urls_and_preserves_siblings() {
        let mut sync_state = StoredSyncState::default();
        let target_read = "https://sync1.example:8443/d";
        let target_write = "https://sync1.example:8443/sync.php";
        let sibling_read = "https://sync1.example:8443/d2";
        let other_read = "https://other.example/d";
        let other_write = "https://other.example/sync.php";

        sync_state
            .etags_by_read_url
            .insert(index_etag_key(target_read), "etag-1".to_string());
        sync_state
            .etags_by_read_url
            .insert(index_etag_key(sibling_read), "etag-sib".to_string());
        sync_state
            .last_modified_by_read_url
            .insert(index_etag_key(target_read), "Mon, 01 Jan 2026".to_string());
        sync_state
            .last_modified_by_read_url
            .insert(index_etag_key(other_read), "Tue, 02 Jan 2026".to_string());
        sync_state
            .slot_etags
            .insert(index_card_etag_key(target_read, "s1", "p1"), "se1".into());
        sync_state.slot_etags.insert(
            index_card_etag_key(sibling_read, "s1", "card"),
            "se2".into(),
        );
        sync_state
            .slot_etags
            .insert(own_wot_etag_key(target_read, "own-pk"), "ow1".into());
        sync_state
            .slot_etags
            .insert(own_wot_etag_key(sibling_read, "own-pk"), "ow2".into());
        sync_state
            .channel_max_bytes_by_write_url
            .insert(channel_max_bytes_key(target_write, "card"), 1024);
        sync_state
            .channel_max_bytes_by_write_url
            .insert(channel_max_bytes_key(other_write, "card"), 2048);
        sync_state
            .card_base_uploaded_at_by_write_url
            .insert(target_write.to_string(), 42);
        sync_state
            .card_base_size_by_write_url
            .insert(target_write.to_string(), 512);
        sync_state
            .card_base_versions_by_write_url
            .insert(target_write.to_string(), Default::default());
        sync_state
            .card_delta_active_by_write_url
            .insert(target_write.to_string(), true);
        sync_state
            .card_last_uploaded_versions_by_write_url
            .insert(target_write.to_string(), Default::default());
        sync_state
            .wot_tombstone_fp_by_write_url
            .insert(target_write.to_string(), "fp".to_string());
        sync_state.last_revocation_check_at.insert(
            format!(
                "{}::{}",
                normalize_sync_url(target_read),
                crate::test_support::test_ed25519_pub_hex(0x11)
            ),
            1000,
        );
        sync_state.last_revocation_check_at.insert(
            format!(
                "{}::{}",
                normalize_sync_url(other_read),
                crate::test_support::test_ed25519_pub_hex(0x22)
            ),
            2000,
        );
        sync_state
            .uploaded_media_blobs
            .insert(format!("{}/::blob1", normalize_sync_url(target_write)));
        sync_state
            .uploaded_media_blobs
            .insert(format!("{}::blob2", normalize_sync_url(other_write)));

        purge_urls_from_sync_state(
            &mut sync_state,
            &[format!("{}/", target_read), target_write.to_string()],
        );

        assert_eq!(sync_state.etags_by_read_url.len(), 1);
        assert!(sync_state
            .etags_by_read_url
            .contains_key(&index_etag_key(sibling_read)));
        assert_eq!(sync_state.slot_etags.len(), 2);
        assert!(sync_state.slot_etags.contains_key(&index_card_etag_key(
            sibling_read,
            "s1",
            "card"
        )));
        assert!(sync_state
            .slot_etags
            .contains_key(&own_wot_etag_key(sibling_read, "own-pk")));
        assert!(!sync_state
            .slot_etags
            .contains_key(&own_wot_etag_key(target_read, "own-pk")));
        assert_eq!(sync_state.last_modified_by_read_url.len(), 1);
        assert!(sync_state
            .last_modified_by_read_url
            .contains_key(&index_etag_key(other_read)));
        assert_eq!(sync_state.channel_max_bytes_by_write_url.len(), 1);
        assert!(sync_state
            .channel_max_bytes_by_write_url
            .contains_key(&channel_max_bytes_key(other_write, "card")));
        assert!(sync_state.card_base_uploaded_at_by_write_url.is_empty());
        assert!(sync_state.card_base_size_by_write_url.is_empty());
        assert!(sync_state.card_base_versions_by_write_url.is_empty());
        assert!(sync_state.card_delta_active_by_write_url.is_empty());
        assert!(sync_state
            .card_last_uploaded_versions_by_write_url
            .is_empty());
        assert!(sync_state.wot_tombstone_fp_by_write_url.is_empty());
        assert_eq!(sync_state.last_revocation_check_at.len(), 1);
        assert_eq!(sync_state.uploaded_media_blobs.len(), 1);
    }

    #[test]
    fn s09_f5_collect_upload_targets_excludes_revoked_disabled_and_unauthorized_syncs() {
        let target_write = "https://sync1.example:8443/sync.php";
        let target_read = "https://sync1.example:8443/d";
        let other_write = "https://other.example/sync.php";
        let other_read = "https://other.example/d";

        let policy = SecurityPolicy {
            market_selected_syncs: vec![
                FrontendSyncDescriptor {
                    write_url: target_write.to_string(),
                    read_url: target_read.to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x11),
                    status: "active".to_string(),
                    ..Default::default()
                },
                FrontendSyncDescriptor {
                    write_url: "https://revoked.example/sync.php".to_string(),
                    read_url: "https://revoked.example/d".to_string(),
                    drop_pub: crate::test_support::test_ed25519_pub_hex(0x22),
                    status: "revoked".to_string(),
                    ..Default::default()
                },
                FrontendSyncDescriptor {
                    write_url: "https://badpub.example/sync.php".to_string(),
                    read_url: "https://badpub.example/d".to_string(),
                    drop_pub: "not-hex".to_string(),
                    status: "active".to_string(),
                    ..Default::default()
                },
            ],
            public_syncs: vec![
                make_active_public_sync(
                    other_write,
                    other_read,
                    &crate::test_support::test_ed25519_pub_hex(0x33),
                    0x44,
                ),
                StoredPublicSync {
                    authorized_channels: vec![],
                    ..make_active_public_sync(
                        "https://wildcard.example/sync.php",
                        "https://wildcard.example/d",
                        &crate::test_support::test_ed25519_pub_hex(0x34),
                        0x45,
                    )
                },
                StoredPublicSync {
                    enabled: false,
                    ..make_active_public_sync(
                        "https://disabled.example/sync.php",
                        "https://disabled.example/d",
                        &crate::test_support::test_ed25519_pub_hex(0x35),
                        0x46,
                    )
                },
                StoredPublicSync {
                    authorized_channels: vec!["post".to_string()],
                    ..make_active_public_sync(
                        "https://postonly.example/sync.php",
                        "https://postonly.example/d",
                        &crate::test_support::test_ed25519_pub_hex(0x36),
                        0x47,
                    )
                },
                StoredPublicSync {
                    access_pubkey: "bad-access-hex".to_string(),
                    ..make_active_public_sync(
                        "https://badaccess.example/sync.php",
                        "https://badaccess.example/d",
                        &crate::test_support::test_ed25519_pub_hex(0x37),
                        0x48,
                    )
                },
                make_revoked_public_sync(
                    "https://pub-rev.example/sync.php",
                    "https://pub-rev.example/d",
                    &crate::test_support::test_ed25519_pub_hex(0x55),
                    0x66,
                    "revoked",
                    (10, None, None),
                ),
            ],
            ..Default::default()
        };
        let targets = collect_upload_targets_for_channel(&policy, None, "card");
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0].write_url, target_write);
        assert_eq!(targets[1].write_url, other_write);
        assert_eq!(targets[2].write_url, "https://wildcard.example/sync.php");
    }

    #[tokio::test]
    async fn test_s09_1_save_public_sync_preserves_sticky_revocation_on_omit_and_postpone() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("s09_1_sticky_rev"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);

        let admin_sk = SigningKey::from_bytes(&[0x31u8; 32]);
        let drop_pub = hex::encode(admin_sk.verifying_key().as_bytes());
        let mode = Arc::new(Mutex::new("omit_revocation"));
        let now_secs = sync_client::current_unix_timestamp().max(2_000_000);
        let (write_url, read_url, shutdown_tx, srv) =
            spawn_public_sync_mock_server(admin_sk, drop_pub.clone(), Arc::clone(&mode), now_secs)
                .await;

        let replacement = crate::models::FrontendSyncReplacementTarget {
            write_url: "https://new-sync.example.org/sync.php".to_string(),
            read_url: "https://new-sync.example.org/d".to_string(),
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x44),
        };
        {
            let mut s = state.lock_service().unwrap();
            state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.public_syncs.push(make_revoked_public_sync(
                        &write_url,
                        &read_url,
                        &drop_pub,
                        0x22,
                        "revoked",
                        (1_000_000, Some("Compromised"), Some(replacement.clone())),
                    ));
                })
                .unwrap();
        }

        // Case 1: Compromised server omits ?info.revocation
        save_public_sync_impl(
            write_url.clone(),
            read_url.clone(),
            drop_pub.clone(),
            None,
            true,
            Some(pw.into()),
            &state,
        )
        .await
        .unwrap();
        {
            let mut s = state.lock_service().unwrap();
            let pol = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
            let ps = &pol.public_syncs[0];
            assert_eq!(ps.status, "revoked");
            assert!(!ps.enabled);
            assert_eq!(ps.sunset_at, Some(1_000_000));
            assert_eq!(ps.revocation_reason.as_deref(), Some("Compromised"));
            assert_eq!(ps.replacement.as_ref(), Some(&replacement));
        }

        // Case 2: Compromised server tries to postpone effective_at into future
        *mode.lock().unwrap() = "postpone_future";
        save_public_sync_impl(
            write_url,
            read_url,
            drop_pub,
            None,
            true,
            Some(pw.into()),
            &state,
        )
        .await
        .unwrap();
        {
            let mut s = state.lock_service().unwrap();
            let pol = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
            let ps = &pol.public_syncs[0];
            assert_eq!(ps.status, "revoked");
            assert!(!ps.enabled);
            assert_eq!(ps.sunset_at, Some(1_000_000));
            assert_eq!(ps.revocation_reason.as_deref(), Some("Compromised"));
            assert_eq!(ps.replacement.as_ref(), Some(&replacement));
        }

        shutdown_tx.send(()).expect("shutdown mock server");
        srv.await.expect("join mock server");
    }

    #[tokio::test]
    async fn test_s09_1_save_public_sync_rejects_metadata_overwrite_on_revoked_and_upgrades_elapsed_sunset(
    ) {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir(
            "s09_1_metadata_overwrite",
        ));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);

        let admin_sk = SigningKey::from_bytes(&[0x55u8; 32]);
        let drop_pub = hex::encode(admin_sk.verifying_key().as_bytes());
        let mode = Arc::new(Mutex::new("fail_info"));
        let now_secs = sync_client::current_unix_timestamp().max(2_000_000);
        let (write_url, read_url, shutdown_tx, srv) =
            spawn_public_sync_mock_server(admin_sk, drop_pub.clone(), Arc::clone(&mode), now_secs)
                .await;

        let legit_replacement = crate::models::FrontendSyncReplacementTarget {
            write_url: "https://legit-overwrite.example.org/sync.php".to_string(),
            read_url: "https://legit-overwrite.example.org/d".to_string(),
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x56),
        };
        {
            let mut s = state.lock_service().unwrap();
            state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.public_syncs.push(make_revoked_public_sync(
                        &write_url,
                        &read_url,
                        &drop_pub,
                        0x24,
                        "deprecating",
                        (
                            1_000_000,
                            Some("Compromised"),
                            Some(legit_replacement.clone()),
                        ),
                    ));
                })
                .unwrap();
        }

        // Case 3: "deprecating" with elapsed sunset_at + ?info failure upgrades to "revoked"
        save_public_sync_impl(
            write_url.clone(),
            read_url.clone(),
            drop_pub.clone(),
            None,
            true,
            Some(pw.into()),
            &state,
        )
        .await
        .unwrap();
        {
            let mut s = state.lock_service().unwrap();
            let pol = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
            assert_eq!(pol.public_syncs[0].status, "revoked");
            assert!(!pol.public_syncs[0].enabled);
            assert_eq!(pol.public_syncs[0].sunset_at, Some(1_000_000));
        }

        // Case 4 (Bug 1 regression): freshly signed immediate notice CANNOT overwrite metadata on revoked
        *mode.lock().unwrap() = "overwrite_immediate";
        save_public_sync_impl(
            write_url,
            read_url,
            drop_pub,
            None,
            true,
            Some(pw.into()),
            &state,
        )
        .await
        .unwrap();
        let pol = {
            let mut s = state.lock_service().unwrap();
            state.get_or_load_security_policy(&mut s, Some(pw)).unwrap()
        };
        let ps = &pol.public_syncs[0];
        assert_eq!(ps.status, "revoked");
        assert!(!ps.enabled);
        assert_eq!(ps.sunset_at, Some(1_000_000));
        assert_eq!(ps.revocation_reason.as_deref(), Some("Compromised"));
        assert_eq!(ps.replacement.as_ref(), Some(&legit_replacement));

        shutdown_tx.send(()).expect("shutdown mock server");
        srv.await.expect("join mock server");
    }

    #[tokio::test]
    async fn test_s09_1_save_public_sync_preserves_deprecating_on_transient_info_failure() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("s09_1_deprecating"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);

        let admin_sk = SigningKey::from_bytes(&[0x32u8; 32]);
        let drop_pub = hex::encode(admin_sk.verifying_key().as_bytes());
        let mode = Arc::new(Mutex::new("fail_info"));
        let now_secs = sync_client::current_unix_timestamp().max(2_000_000);
        let (write_url, read_url, shutdown_tx, srv) =
            spawn_public_sync_mock_server(admin_sk, drop_pub.clone(), Arc::clone(&mode), now_secs)
                .await;

        let future_sunset = now_secs + 86_400 * 14;
        let replacement = crate::models::FrontendSyncReplacementTarget {
            write_url: "https://next-sync.example.org/sync.php".to_string(),
            read_url: "https://next-sync.example.org/d".to_string(),
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x45),
        };
        {
            let mut s = state.lock_service().unwrap();
            state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.public_syncs.push(make_revoked_public_sync(
                        &write_url,
                        &read_url,
                        &drop_pub,
                        0x23,
                        "deprecating",
                        (
                            future_sunset,
                            Some("Planned move"),
                            Some(replacement.clone()),
                        ),
                    ));
                })
                .unwrap();
        }

        save_public_sync_impl(
            write_url.clone(),
            read_url.clone(),
            drop_pub.clone(),
            None,
            true,
            Some(pw.into()),
            &state,
        )
        .await
        .unwrap();
        {
            let mut s = state.lock_service().unwrap();
            let pol = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
            let ps = &pol.public_syncs[0];
            assert_eq!(ps.status, "deprecating");
            assert_eq!(ps.sunset_at, Some(future_sunset));
            assert_eq!(ps.revocation_reason.as_deref(), Some("Planned move"));
            assert_eq!(ps.replacement.as_ref(), Some(&replacement));
        }

        *mode.lock().unwrap() = "omit_revocation";
        save_public_sync_impl(
            write_url,
            read_url,
            drop_pub,
            None,
            true,
            Some(pw.into()),
            &state,
        )
        .await
        .unwrap();
        {
            let mut s = state.lock_service().unwrap();
            let pol = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
            let ps = &pol.public_syncs[0];
            assert_eq!(ps.status, "active");
            assert_eq!(ps.sunset_at, None);
            assert_eq!(ps.revocation_reason, None);
            assert_eq!(ps.replacement, None);
        }

        shutdown_tx.send(()).expect("shutdown mock server");
        srv.await.expect("join mock server");
    }

    #[tokio::test]
    async fn test_check_revocations_disables_newly_revoked_public_sync() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("check_rev_disable_ps"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);

        let now_secs = sync_client::current_unix_timestamp().max(2_000_000);
        let active_sk = SigningKey::from_bytes(&[0x51u8; 32]);
        let active_drop_pub = hex::encode(active_sk.verifying_key().as_bytes());
        let (active_write, active_read, active_tx, active_srv) =
            spawn_revocation_mock_server(|write_url| {
                sync_client::sign_revocation_notice(
                    &active_sk,
                    write_url,
                    now_secs - 60,
                    now_secs - 10,
                    Some("Server retired".to_string()),
                    None,
                )
                .unwrap()
            })
            .await;

        {
            let mut s = state.lock_service().unwrap();
            state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.public_syncs.push(make_active_public_sync(
                        &active_write,
                        &active_read,
                        &active_drop_pub,
                        0x21,
                    ));
                })
                .unwrap();
        }

        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let mut policy = {
            let mut s = state.lock_service().unwrap();
            state.get_or_load_security_policy(&mut s, Some(pw)).unwrap()
        };
        let mut sync_state = StoredSyncState::default();
        let client = sync_client::create_sync_http_client();

        let revoked_own = check_revocations(
            &client,
            &state,
            &auth.token,
            &mut policy,
            &mut sync_state,
            now_secs,
            Some(pw),
        )
        .await;
        assert_eq!(revoked_own.len(), 1);
        assert_eq!(revoked_own[0].write_url, active_write);

        let saved_policy = {
            let mut s = state.lock_service().unwrap();
            state.get_or_load_security_policy(&mut s, Some(pw)).unwrap()
        };
        assert_eq!(saved_policy.public_syncs[0].status, "revoked");
        assert!(!saved_policy.public_syncs[0].enabled);

        active_tx.send(()).expect("shutdown active server");
        active_srv.await.expect("join active server");
    }

    #[tokio::test]
    async fn test_check_revocations_enforces_sticky_revocation_across_policy_and_contacts() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir(
            "check_revocations_sticky",
        ));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);

        let now_secs = sync_client::current_unix_timestamp().max(2_000_000);
        let sticky_sk = SigningKey::from_bytes(&[0x52u8; 32]);
        let sticky_drop_pub = hex::encode(sticky_sk.verifying_key().as_bytes());
        let (sticky_write, sticky_read, sticky_tx, sticky_srv) =
            spawn_revocation_mock_server(|write_url| {
                sync_client::sign_revocation_notice(
                    &sticky_sk,
                    write_url,
                    now_secs,
                    now_secs + 86_400 * 30,
                    Some("Postponed".to_string()),
                    Some(sync_client::SyncReplacementTarget {
                        write_url: "https://attacker-sync.example.org/sync.php".to_string(),
                        read_url: "https://attacker-sync.example.org/d".to_string(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0x53),
                    }),
                )
                .unwrap()
            })
            .await;
        let legit_replacement = crate::models::FrontendSyncReplacementTarget {
            write_url: "https://legit-new.example.org/sync.php".to_string(),
            read_url: "https://legit-new.example.org/d".to_string(),
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x54),
        };

        let revoked_desc =
            |slot_id: Option<&str>, rep: Option<crate::models::FrontendSyncReplacementTarget>| {
                FrontendSyncDescriptor {
                    write_url: sticky_write.clone(),
                    read_url: sticky_read.clone(),
                    slot_id: slot_id.map(str::to_string),
                    drop_pub: sticky_drop_pub.clone(),
                    status: "revoked".to_string(),
                    sunset_at: Some(1_000_000),
                    revocation_reason: Some("Compromised".to_string()),
                    replacement: rep,
                    ..Default::default()
                }
            };

        {
            let mut s = state.lock_service().unwrap();
            state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.market_selected_syncs
                        .push(revoked_desc(None, Some(legit_replacement.clone())));
                    p.public_syncs.push(make_revoked_public_sync(
                        &sticky_write,
                        &sticky_read,
                        &sticky_drop_pub,
                        0x22,
                        "revoked",
                        (
                            1_000_000,
                            Some("Compromised"),
                            Some(legit_replacement.clone()),
                        ),
                    ));
                })
                .unwrap();

            let mut ab = FrontendAddressBook::default();
            ab.contacts.insert(
                "did:key:zContactSticky".to_string(),
                make_test_contact(
                    "did:key:zContactSticky",
                    vec![revoked_desc(
                        Some("slot-1"),
                        Some(legit_replacement.clone()),
                    )],
                ),
            );
            ab.contacts.insert(
                "did:key:zContactNoRep".to_string(),
                make_test_contact(
                    "did:key:zContactNoRep",
                    vec![revoked_desc(Some("slot-2"), None)],
                ),
            );
            crate::state::save_store(&mut s, crate::state::STORE_ADDRESS_BOOK, &ab, Some(pw))
                .unwrap();
        }

        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let mut policy = {
            let mut s = state.lock_service().unwrap();
            state.get_or_load_security_policy(&mut s, Some(pw)).unwrap()
        };
        let mut sync_state = StoredSyncState::default();
        let client = sync_client::create_sync_http_client();
        let revoked_own = check_revocations(
            &client,
            &state,
            &auth.token,
            &mut policy,
            &mut sync_state,
            now_secs,
            Some(pw),
        )
        .await;
        assert_eq!(revoked_own.len(), 2);

        let saved_policy = {
            let mut s = state.lock_service().unwrap();
            state.get_or_load_security_policy(&mut s, Some(pw)).unwrap()
        };
        assert_eq!(saved_policy.public_syncs[0].sunset_at, Some(1_000_000));
        assert_eq!(
            saved_policy.public_syncs[0].replacement.as_ref(),
            Some(&legit_replacement)
        );
        assert_eq!(
            saved_policy.market_selected_syncs[0].sunset_at,
            Some(1_000_000)
        );

        let saved_contacts = {
            let mut s = state.lock_service().unwrap();
            state.load_contacts(&mut s, Some(pw)).unwrap()
        };
        let c_rep = saved_contacts
            .iter()
            .find(|c| c.did == "did:key:zContactSticky")
            .unwrap();
        assert_eq!(c_rep.syncs[0].write_url, legit_replacement.write_url);
        assert_eq!(c_rep.syncs[0].read_url, legit_replacement.read_url);
        assert_eq!(c_rep.syncs[0].drop_pub, legit_replacement.drop_pub);
        assert_eq!(c_rep.syncs[0].slot_id, None);
        assert_eq!(c_rep.syncs[0].status, "unverified");

        let c_norep = saved_contacts
            .iter()
            .find(|c| c.did == "did:key:zContactNoRep")
            .unwrap();
        assert_eq!(c_norep.syncs[0].status, "revoked");
        assert_eq!(c_norep.syncs[0].sunset_at, Some(1_000_000));
        assert_eq!(c_norep.syncs[0].replacement, None);

        sticky_tx.send(()).expect("shutdown sticky server");
        sticky_srv.await.expect("join sticky server");
    }

    #[tokio::test]
    async fn test_save_public_sync_rejects_drop_pub_pin_mismatch_and_saves_channel_max_bytes() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("pin_and_max_bytes"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);

        let pinned_write = "https://pinned.example.org/sync.php";
        let pinned_read = "https://pinned.example.org/d";
        let expected_pub = crate::test_support::test_ed25519_pub_hex(0x61);
        let wrong_pub = crate::test_support::test_ed25519_pub_hex(0x62);
        {
            let mut s = state.lock_service().unwrap();
            state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.public_syncs.push(make_active_public_sync(
                        pinned_write,
                        pinned_read,
                        &expected_pub,
                        0x25,
                    ));
                })
                .unwrap();
        }

        let pin_err = save_public_sync_impl(
            pinned_write.to_string(),
            pinned_read.to_string(),
            wrong_pub,
            None,
            true,
            Some(pw.into()),
            &state,
        )
        .await
        .unwrap_err();
        assert!(pin_err
            .message
            .starts_with("Public sync key pin mismatch for "));

        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        save_channel_max_bytes_updates(
            &state,
            &auth.token,
            Some(pw),
            &[
                (format!("{}/", pinned_write), "card".to_string(), 65_536),
                (pinned_write.to_string(), "wot".to_string(), 0),
            ],
        );
        // Repeating the identical update performs a clean no-op write
        save_channel_max_bytes_updates(
            &state,
            &auth.token,
            Some(pw),
            &[(pinned_write.to_string(), "card".to_string(), 65_536)],
        );

        let mut s = state.lock_service().unwrap();
        let sync_after: StoredSyncState =
            crate::state::load_store_opt(&mut s, crate::state::STORE_MARKET_SYNC, Some(pw))
                .unwrap()
                .unwrap();
        assert_eq!(sync_after.channel_max_bytes_by_write_url.len(), 1);
        assert_eq!(
            sync_after
                .channel_max_bytes_by_write_url
                .get(&channel_max_bytes_key(pinned_write, "card")),
            Some(&65_536)
        );
    }

    #[test]
    fn persist_channel_max_bytes_diff_merges_3way_and_preserves_state_on_load_error() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("persist_max_bytes_3way"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();

        let post_key = channel_max_bytes_key("https://sync.example.org/sync.php", "post");
        let evicted_post_key = channel_max_bytes_key("https://old.example.org/sync.php", "post");
        let concurrent_card_key =
            channel_max_bytes_key("https://sync.example.org/sync.php", "card");

        // Snapshot baseline as seen at start of outbox flush.
        let mut baseline = std::collections::BTreeMap::new();
        baseline.insert(evicted_post_key.clone(), 524_288);
        baseline.insert(concurrent_card_key.clone(), 131_072);

        // Concurrent card_sync updated :card to 65_536 and updated unrelated fields in STORE_MARKET_SYNC.
        {
            let mut s = state.lock_service().unwrap();
            let mut concurrent_sync = StoredSyncState {
                channel_max_bytes_by_write_url: baseline.clone(),
                last_upload_at: Some(1_760_000_123),
                ..Default::default()
            };
            concurrent_sync
                .channel_max_bytes_by_write_url
                .insert(concurrent_card_key.clone(), 65_536);
            concurrent_sync.etags_by_read_url.insert(
                "https://sync.example.org/d/card".to_string(),
                "\"etag-1\"".to_string(),
            );
            state
                .save_sync_state(&mut s, &concurrent_sync, Some(pw))
                .unwrap();
        }

        // Outbox evicted stale old :post limit and added new :post limit.
        let mut working = baseline.clone();
        working.remove(&evicted_post_key);
        working.insert(post_key.clone(), 262_144);

        persist_channel_max_bytes_diff(&state, &auth.token, Some(pw), &baseline, &working);

        // 1. Wrong password during load_store_or_default must NOT wipe STORE_MARKET_SYNC with default.
        let mut working_next = working.clone();
        working_next.insert(post_key.clone(), 32_768);
        persist_channel_max_bytes_diff(
            &state,
            &auth.token,
            Some("WrongPass!"),
            &working,
            &working_next,
        );

        let mut s = state.lock_service().unwrap();
        let after: StoredSyncState =
            crate::state::load_store_opt(&mut s, crate::state::STORE_MARKET_SYNC, Some(pw))
                .unwrap()
                .expect("STORE_MARKET_SYNC must still exist after wrong-password abort");
        assert_eq!(after.last_upload_at, Some(1_760_000_123));
        assert_eq!(
            after
                .etags_by_read_url
                .get("https://sync.example.org/d/card")
                .map(String::as_str),
            Some("\"etag-1\"")
        );
        assert_eq!(
            after
                .channel_max_bytes_by_write_url
                .get(&concurrent_card_key),
            Some(&65_536),
            "Concurrent :card limit update must survive 3-way merge"
        );
        assert_eq!(
            after.channel_max_bytes_by_write_url.get(&post_key),
            Some(&262_144)
        );
        assert!(!after
            .channel_max_bytes_by_write_url
            .contains_key(&evicted_post_key));
    }

    async fn spawn_delete_tracking_sync_server(
        recorded: Arc<Mutex<Vec<String>>>,
        drop_pub: String,
    ) -> (
        String,
        String,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let read_url = format!("http://127.0.0.1:{}/d", port);
        let write_url_srv = write_url.clone();
        let read_url_srv = read_url.clone();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();

        let srv = tokio::spawn(async move {
            loop {
                tokio::select! {
                    sig = &mut shutdown_rx => {
                        sig.expect("delete tracking shutdown");
                        break;
                    }
                    accepted = listener.accept() => {
                        let (mut stream, _) = accepted.unwrap();
                        let rec = Arc::clone(&recorded);
                        let dp = drop_pub.clone();
                        let wu = write_url_srv.clone();
                        let ru = read_url_srv.clone();
                        tokio::spawn(async move {
                            let Some(head) = read_http_request_head(&mut stream).await else {
                                return;
                            };
                            let first_line = head.lines().next().unwrap_or("");
                            if first_line.starts_with("GET ") && first_line.contains("?info") {
                                let info = serde_json::json!({
                                    "drop_pub": dp,
                                    "write_url": wu,
                                    "read_url": ru,
                                })
                                .to_string();
                                write_http_response(&mut stream, "200 OK", "", "application/json", &info).await;
                                return;
                            }
                            if first_line.starts_with("DELETE ") {
                                let ch = head
                                    .lines()
                                    .find_map(|l| {
                                        l.strip_prefix("X-Channel: ")
                                            .or_else(|| l.strip_prefix("x-channel: "))
                                    })
                                    .unwrap_or("")
                                    .trim();
                                rec.lock().unwrap().push(format!("{}|ch={}", first_line, ch));
                            }
                            write_http_response(&mut stream, "200 OK", "", "application/json", "{}").await;
                        });
                    }
                }
            }
        });

        (write_url, read_url, shutdown_tx, srv)
    }

    #[tokio::test]
    async fn remove_public_sync_deletes_user_data_slots_preserving_wot_and_account() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("rm_pub_sync_pfx"));
        let pw = "StrongPassword123!";
        let mut svc = human_money_core::app_service::AppService::new(&dir_guard.0).unwrap();
        svc.create_profile(
            "Firma",
            crate::test_support::ALICE_PHRASE,
            None,
            pw,
            human_money_core::MnemonicLanguage::English,
            "inst-1".to_string(),
            false,
            human_money_core::ProfileCreationOrigin::Fresh,
        )
        .unwrap();
        let state = crate::test_support::create_test_state(svc);
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let drop_pub = hex::encode([0x44u8; 32]);
        let (write_url, read_url, shutdown_tx, srv_task) =
            spawn_delete_tracking_sync_server(Arc::clone(&recorded), drop_pub.clone()).await;

        {
            let mut s = state.lock_service().unwrap();
            let mut pub_sync = make_active_public_sync(&write_url, &read_url, &drop_pub, 0x44);
            pub_sync.access_pubkey = "a".repeat(64);
            let policy = SecurityPolicy {
                public_syncs: vec![pub_sync],
                ..Default::default()
            };
            state
                .save_security_policy(&mut s, policy, Some(pw))
                .unwrap();
        }

        remove_public_sync_impl(write_url, true, Some(pw.to_string()), &state)
            .await
            .unwrap();

        let deletes = recorded.lock().unwrap().clone();
        assert_eq!(deletes.len(), 6);
        assert!(deletes.iter().any(|d| d.ends_with("|ch=card")));
        assert!(deletes.iter().any(|d| d.ends_with("|ch=card_delta")));
        assert!(deletes.iter().any(|d| d.ends_with("|ch=wot")));
        assert!(deletes.iter().any(|d| d.ends_with("|ch=backup")));
        assert!(deletes.iter().any(|d| d.ends_with("|ch=backup_delta")));
        assert!(deletes.iter().any(|d| d.ends_with("|ch=post")));
        assert!(!deletes.iter().any(|d| d.contains("?account")));

        {
            let mut s = state.lock_service().unwrap();
            let after = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
            assert!(after.public_syncs.is_empty());
        }

        shutdown_tx
            .send(())
            .expect("delete tracking shutdown signal");
        srv_task.await.expect("delete tracking server join");
    }

    #[tokio::test]
    async fn delete_public_sync_account_sends_account_delete_and_clears_local() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("del_pub_acct"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let drop_pub = hex::encode([0x55u8; 32]);
        let (write_url, read_url, shutdown_tx, srv_task) =
            spawn_delete_tracking_sync_server(Arc::clone(&recorded), drop_pub.clone()).await;

        {
            let mut s = state.lock_service().unwrap();
            let mut pub_sync = make_active_public_sync(&write_url, &read_url, &drop_pub, 0x55);
            pub_sync.access_pubkey = "b".repeat(64);
            let policy = SecurityPolicy {
                public_syncs: vec![pub_sync],
                ..Default::default()
            };
            state
                .save_security_policy(&mut s, policy, Some(pw))
                .unwrap();
        }

        delete_public_sync_account_impl(write_url, Some(pw.to_string()), &state)
            .await
            .unwrap();

        let deletes = recorded.lock().unwrap().clone();
        assert_eq!(deletes.len(), 1);
        assert!(deletes[0].contains("?account"));

        {
            let mut s = state.lock_service().unwrap();
            let after = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
            assert!(after.public_syncs.is_empty());
        }

        shutdown_tx
            .send(())
            .expect("delete account shutdown signal");
        srv_task.await.expect("delete account server join");
    }

    fn seed_test_recovery_guardian(state: &AppState, pw: &str) {
        use crate::models::recovery::{
            GuardianAssignmentRecord, GuardianAssignmentStatus, RecoveryOwnerState,
        };
        let owner_did = state
            .lock_service()
            .unwrap()
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let bob_did = human_money_core::crypto::create_user_id(
            &ed25519_dalek::SigningKey::from_bytes(&[0xBB; 32]).verifying_key(),
        )
        .unwrap();
        let sealed_entry = humoco_market::GuardianVaultEntry {
            owner_did,
            owner_display_name: "Alice".to_string(),
            rotation_epoch: 1,
            threshold_m: 2,
            total_n: 2,
            share: humoco_market::ShamirShare {
                index: 1,
                y: [0x11; 32],
            },
            share_commitments: vec![[0x22; 16], [0x33; 16]],
            r_enc: vec![0x44; 32],
            kdf_params: humoco_market::RecoveryKdfParams {
                m_kib: 1024,
                t_cost: 1,
                p_cost: 1,
                salt: [0x55; 16],
            },
            question_ids: [1, 2, 3],
            owner_sig: [0x66; 64],
            backup_sync_descriptors: Vec::new(),
            updated_at: 1_760_000_000,
        };
        let owner_state = RecoveryOwnerState {
            rotation_epoch: 1,
            threshold_m: 2,
            question_ids: [1, 2, 3],
            guardians: vec![GuardianAssignmentRecord {
                user_id: bob_did,
                display_name: "Bob".to_string(),
                share_index: 1,
                status: GuardianAssignmentStatus::Confirmed {
                    acked_at: 1_760_000_000,
                },
                assigned_at: 1_760_000_000,
                sealed_entry,
            }],
            ..Default::default()
        };
        let mut s = state.lock_service().unwrap();
        crate::state::save_store(
            &mut s,
            crate::state::STORE_RECOVERY_OWNER,
            &owner_state,
            Some(pw),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn remove_public_sync_with_configured_guardian_does_not_self_deadlock_and_enqueues_locator(
    ) {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("rem_pub_guardian_dl"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        seed_test_recovery_guardian(&state, pw);
        let write_url = "https://sync-remove.example.org/sync.php".to_string();
        let read_url = "https://sync-remove.example.org/d";
        let drop_pub = hex::encode([0x66u8; 32]);
        {
            let mut s = state.lock_service().unwrap();
            let policy = SecurityPolicy {
                public_syncs: vec![make_active_public_sync(
                    &write_url, read_url, &drop_pub, 0x66,
                )],
                ..Default::default()
            };
            state
                .save_security_policy(&mut s, policy, Some(pw))
                .unwrap();
        }

        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            remove_public_sync_impl(write_url, false, Some(pw.to_string()), &state),
        )
        .await
        .expect("remove_public_sync_impl with guardian must not self-deadlock on post_op_lock")
        .unwrap();

        let mut s = state.lock_service().unwrap();
        let after = state.get_or_load_security_policy(&mut s, Some(pw)).unwrap();
        assert!(after.public_syncs.is_empty());
        let ps =
            crate::services::post_service::load_post_state_with_service(&mut s, Some(pw)).unwrap();
        assert_eq!(
            ps.outbox_entries.len(),
            1,
            "must enqueue exactly 1 GuardianLocatorUpdate after public_sync removal"
        );
    }

    #[tokio::test]
    async fn remove_public_sync_releases_all_op_locks_before_guardian_locator_enqueue() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("rem_pub_op_locks"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = Arc::new(crate::test_support::create_test_state(svc));
        seed_test_recovery_guardian(&state, pw);
        let write_url = "https://sync-locks.example.org/sync.php".to_string();
        let read_url = "https://sync-locks.example.org/d";
        let drop_pub = hex::encode([0x77u8; 32]);
        {
            let mut s = state.lock_service().unwrap();
            let policy = SecurityPolicy {
                public_syncs: vec![make_active_public_sync(
                    &write_url, read_url, &drop_pub, 0x77,
                )],
                ..Default::default()
            };
            state
                .save_security_policy(&mut s, policy, Some(pw))
                .unwrap();
        }

        // Hold recovery_op_lock so enqueue_guardian_locator_updates_if_configured pauses at its entry.
        let rec_guard = state.recovery_op_lock.lock().await;
        let state_bg = Arc::clone(&state);
        let pw_bg = pw.to_string();
        let wu_bg = write_url.clone();
        let handle = tokio::spawn(async move {
            remove_public_sync_impl(wu_bg, false, Some(pw_bg), &state_bg).await
        });

        let state_poll = Arc::clone(&state);
        let pw_poll = pw.to_string();
        tokio::time::timeout(std::time::Duration::from_secs(2), async move {
            loop {
                {
                    let mut s = state_poll.lock_service().unwrap();
                    if state_poll
                        .get_or_load_security_policy(&mut s, Some(&pw_poll))
                        .unwrap()
                        .public_syncs
                        .is_empty()
                    {
                        break;
                    }
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("local public_sync removal should commit cleanly");

        // All three lower op locks must already be dropped while recovery_op_lock is still held.
        let b_try = state.backup_op_lock.try_lock();
        let p_try = state.post_op_lock.try_lock();
        let m_try = state.market_op_lock.try_lock();
        assert!(
            b_try.is_ok(),
            "backup_op_lock must be dropped before recovery enqueue"
        );
        assert!(
            p_try.is_ok(),
            "post_op_lock must be dropped before recovery enqueue"
        );
        assert!(
            m_try.is_ok(),
            "market_op_lock must be dropped before recovery enqueue"
        );
        drop((b_try, p_try, m_try));

        drop(rec_guard);
        tokio::time::timeout(std::time::Duration::from_secs(2), handle)
            .await
            .expect("task must complete once recovery_op_lock releases")
            .unwrap()
            .unwrap();
    }

    #[test]
    fn k1_foreign_wot_slot_self_snapshot_is_never_accepted() {
        let alice_sk = ed25519_dalek::SigningKey::from_bytes(&[1u8; 32]);
        let alice_vk = alice_sk.verifying_key();
        let alice_did = human_money_core::crypto::create_user_id(&alice_vk).unwrap();
        let alice_x_sk = human_money_core::crypto::ed25519_sk_to_x25519_sk(&alice_sk);
        let mallory_did = human_money_core::crypto::create_user_id(
            &ed25519_dalek::SigningKey::from_bytes(&[2u8; 32]).verifying_key(),
        )
        .unwrap();

        let forged_snap = super::super::wot_sync::WotSelfSyncSnapshot {
            own_contacts: std::collections::BTreeMap::from([(
                mallory_did,
                humoco_wot::OwnTrustEntry {
                    level: 3,
                    desired_hops: 2,
                    updated_at: 999,
                },
            )]),
            tombstones: std::collections::BTreeMap::new(),
            own_list_max_hops: 2,
            max_hops_updated_at: 0,
        };
        let (wire_bytes, _) = super::super::wot_sync::encode_signed_wot_self_snapshot(
            &forged_snap,
            &alice_did,
            &alice_sk,
            1_795_000_000,
        )
        .unwrap();
        let blob = humoco_market::seal_multi_class_slot_blob(
            &[(wire_bytes.as_slice(), &[alice_vk])],
            262_144,
        )
        .unwrap();

        let mut outcome = PollOutcome {
            polled_syncs: 0,
            decrypted_slots: 0,
            decoded_card_bundles: Vec::new(),
            decoded_wot_packages: Vec::new(),
            decoded_wot_self_snapshots: Vec::new(),
            sync_health_updates: Vec::new(),
        };
        let mut sync_state = StoredSyncState::default();
        let mut errors = super::super::SyncErrorTracker::default();
        let mut decode_ctx = SlotDecodeContext {
            my_x25519_sk: &alice_x_sk,
            sync_state: &mut sync_state,
            outcome: &mut outcome,
            errors: &mut errors,
        };
        process_wot_slot_blob(
            &mut decode_ctx,
            &blob,
            "https://peer-slot.example.org/d",
            "foreign wot slot",
            true,
        );
        assert!(outcome.decoded_wot_self_snapshots.is_empty());
        assert!(outcome.decoded_wot_packages.is_empty());
        assert!(errors.errors.is_empty());
    }

    #[tokio::test]
    async fn channel_reader_index_fast_skip_prefers_entry_etag_over_opaque_static_get_etag() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        use tokio::io::AsyncWriteExt;

        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("cr_idx_fast_skip"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let id_ctx = {
            let s = state.lock_service().unwrap();
            SyncIdentityContext::from_service(&s, Some(pw)).unwrap()
        };

        let slot_id = crate::test_support::test_ed25519_pub_hex(0x61);
        let slot_blob = b"opaque-placeholder-card-blob".to_vec();
        let entry_sha = sync_client::slot_content_etag(&slot_blob);
        let index_etag = Arc::new(Mutex::new("idx-v1".to_string()));
        let slot_get_count = Arc::new(AtomicUsize::new(0));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (ie, sgc, sb, sid, esha) = (
            Arc::clone(&index_etag),
            Arc::clone(&slot_get_count),
            slot_blob,
            slot_id.clone(),
            entry_sha.clone(),
        );
        let srv_handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (ie, sgc, sb, sid, esha) = (
                    Arc::clone(&ie),
                    Arc::clone(&sgc),
                    sb.clone(),
                    sid.clone(),
                    esha.clone(),
                );
                tokio::spawn(async move {
                    let Some(req) = read_http_request_head(&mut stream).await else {
                        return;
                    };
                    let path = req
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("");
                    let resp = if path == "/d/index.json" {
                        let idx = ie.lock().unwrap().clone();
                        let body = serde_json::json!([{
                            "id": sid,
                            "prefix": serde_json::Value::Null,
                            "channel": "card",
                            "mtime": 1_700_000_000u64,
                            "size": sb.len(),
                            "etag": esha,
                        }])
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"{}\"\r\nContent-Length: {}\r\n\r\n{}",
                            idx, body.len(), body
                        )
                        .into_bytes()
                    } else if path == format!("/d/{}.card.bin", sid) {
                        sgc.fetch_add(1, Ordering::SeqCst);
                        let mut hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nETag: \"1c-apache-deadbeef\"\r\nContent-Length: {}\r\n\r\n",
                            sb.len()
                        )
                        .into_bytes();
                        hdr.extend_from_slice(&sb);
                        hdr
                    } else {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()
                    };
                    stream.write_all(&resp).await.expect("mock write ok");
                });
            }
        });

        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let read_url = format!("http://127.0.0.1:{}/d", port);
        let ui_prefs = UiPreferences::default();
        let security_policy = SecurityPolicy {
            market_selected_syncs: vec![FrontendSyncDescriptor {
                write_url,
                read_url: read_url.clone(),
                slot_id: None,
                drop_pub: crate::test_support::test_ed25519_pub_hex(0x62),
                status: "active".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let client = sync_client::create_sync_http_client();
        let mut sync_state = StoredSyncState::default();
        let mut errors = super::super::SyncErrorTracker::default();
        let poll1 = poll_sync_channels(
            &client,
            &state,
            &auth.token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            1_700_000_010,
            Some(pw),
            &mut sync_state,
            &mut errors,
        )
        .await;
        assert_eq!(poll1.polled_syncs, 1);
        assert_eq!(slot_get_count.load(Ordering::SeqCst), 1);
        assert_eq!(
            sync_state
                .slot_etags
                .get(&index_card_etag_key(&read_url, &slot_id, "card"))
                .map(String::as_str),
            Some(entry_sha.as_str())
        );

        // Index ETag rotates while slot entry.etag stays identical -> fast-skip with 0 extra slot GETs
        *index_etag.lock().unwrap() = "idx-v2".to_string();
        let poll2 = poll_sync_channels(
            &client,
            &state,
            &auth.token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            1_700_000_020,
            Some(pw),
            &mut sync_state,
            &mut errors,
        )
        .await;
        assert_eq!(poll2.polled_syncs, 1);
        assert_eq!(
            slot_get_count.load(Ordering::SeqCst),
            1,
            "unchanged entry.etag must skip static GET even when server emits opaque Apache ETag"
        );
        srv_handle.abort();
    }
}
