pub mod admin;
pub mod card_sync;
pub mod channel_reader;
pub mod media_sync;
pub mod starter_sync;
pub mod wot_sync;

#[cfg(test)]
pub(crate) use admin::sync_channel_members_impl;
pub use admin::{
    compute_admin_sync_members_with_stats, compute_channel_members_hash, delete_sync_admin_impl,
    finalize_sync_setup_impl, get_rust_sync_config_impl, get_sync_admin_status_impl,
    prepare_sync_setup_impl, revoke_own_sync_server_impl, test_sync_connection_impl,
    update_sync_admin_config_impl,
};
pub(crate) use card_sync::probe_contact_syncs_with_session;
pub use card_sync::{
    discover_available_syncs_impl, probe_contact_syncs_impl, set_selected_upload_syncs_impl,
    set_selected_upload_syncs_with_options_impl,
};
pub use channel_reader::{
    delete_public_sync_account_impl, probe_public_sync_impl, remove_public_sync_impl,
    save_public_sync_impl,
};
pub use starter_sync::{
    cancel_sync_connect_impl, connect_starter_sync_impl, connect_sync_from_list_impl,
    probe_sync_or_list_impl,
};
pub use wot_sync::preview_contact_trust_change_impl;

use std::collections::HashSet;

use crate::models::{
    FrontendAppNotice, FrontendError, FrontendMarketSyncResult, FrontendSyncOverviewStatus,
    MarketSyncStatus,
};
use crate::services::common::{normalize_sync_url, SyncIdentityContext};
use crate::settings::SYNC_MARKET_POLL_COOLDOWN_SECS;
use crate::state::{
    load_store_or_default, sync_endpoint_key, AppState, ProfileBatchCommit, STORE_ADDRESS_BOOK,
    STORE_APP_NOTICES, STORE_MARKET_CARDS, STORE_MARKET_SYNC,
};
use crate::sync_client;

#[derive(Debug, Default)]
pub(crate) struct SyncErrorTracker {
    pub errors: Vec<String>,
    pub max_retry_after_secs: Option<u64>,
}

impl SyncErrorTracker {
    pub(crate) fn push(&mut self, msg: String) {
        self.errors.push(msg);
    }

    pub(crate) fn record_retry_after(&mut self, secs: Option<u64>) {
        if let Some(secs) = secs {
            self.max_retry_after_secs = Some(
                self.max_retry_after_secs
                    .map_or(secs, |prev| prev.max(secs)),
            );
        }
    }

    pub(crate) fn record_sync_error(
        &mut self,
        state: &AppState,
        url: &str,
        err: &sync_client::SyncClientError,
        msg: String,
    ) {
        self.record_channel_sync_error(state, url, "default", err, msg);
    }

    pub(crate) fn record_channel_sync_error(
        &mut self,
        state: &AppState,
        url: &str,
        channel: &str,
        err: &sync_client::SyncClientError,
        msg: String,
    ) {
        state.record_origin_cooldown_for_channel_error(url, channel, err);
        self.record_retry_after(err.retry_after_secs());
        self.errors.push(msg);
    }
}

pub async fn sync_market_channels_impl(
    is_wifi: Option<bool>,
    force_upload: Option<bool>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendMarketSyncResult, FrontendError> {
    sync_market_channels_with_options(is_wifi, force_upload, None, password, state).await
}

pub async fn sync_market_channels_with_options(
    is_wifi: Option<bool>,
    force_upload: Option<bool>,
    respect_cooldown: Option<bool>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendMarketSyncResult, FrontendError> {
    let _market_guard = state.market_op_lock.lock().await;
    let auth =
        state.authorize_session(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    let session = &auth.token;
    let pw = auth.pw();

    let (ui_prefs, mut security_policy) = state.with_session_required(
        session,
        "Active wallet session changed before market sync could start",
        |service| {
            let ui_prefs = state
                .get_or_load_ui_preferences(service, pw)
                .map_err(FrontendError::from)?;
            let security_policy = state
                .get_or_load_security_policy(service, pw)
                .map_err(FrontendError::from)?;
            Ok((ui_prefs, security_policy))
        },
    )?;

    if ui_prefs.market_poll_wifi_only && is_wifi == Some(false) {
        return Ok(FrontendMarketSyncResult {
            status: MarketSyncStatus::SkippedWifiOnly,
            uploaded_to: 0,
            polled_syncs: 0,
            decrypted_slots: 0,
            imported_cards: 0,
            applied_tombstones: 0,
            new_ads: 0,
            imported_wot_lists: 0,
            errors: Vec::new(),
            retry_after_secs: None,
            revoked_own_syncs: Vec::new(),
        });
    }

    let client = sync_client::create_sync_http_client();
    let mut err_tracker = SyncErrorTracker::default();
    let mut uploaded_to = 0;
    let mut polled_syncs = 0;
    let mut decrypted_slots = 0;
    let mut imported_cards = 0;
    let mut applied_tombstones = 0;
    let mut new_ads = 0;
    let mut imported_wot_lists = 0;
    let now_secs = sync_client::current_unix_timestamp();

    // 1. Ensure own DropAdmin channel members are up-to-date on server
    admin::refresh_own_admin_members_locked(&client, state, session, pw, &mut err_tracker).await;

    // 2. Load identity context, active own sync descriptor, and sync state
    let Some((id_ctx, own_sync_fe, mut sync_state)) = state.with_session(session, |service| {
        let id_ctx = SyncIdentityContext::from_service(service, pw)?;
        let own_sync_fe =
            crate::services::common::load_active_own_sync_descriptor(state, service, pw);
        let sync_state =
            load_store_or_default(service, STORE_MARKET_SYNC, pw).map_err(FrontendError::from)?;
        Ok((id_ctx, own_sync_fe, sync_state))
    })?
    else {
        return Ok(FrontendMarketSyncResult {
            status: MarketSyncStatus::SessionSuperseded,
            uploaded_to: 0,
            polled_syncs: 0,
            decrypted_slots: 0,
            imported_cards: 0,
            applied_tombstones: 0,
            new_ads: 0,
            imported_wot_lists: 0,
            errors: err_tracker.errors,
            retry_after_secs: err_tracker.max_retry_after_secs,
            revoked_own_syncs: Vec::new(),
        });
    };
    let baseline_sync_state = sync_state.clone();

    // 2a. Upload card channel + ad media blobs and garbage-collect orphaned media blobs
    let card_upload_targets = channel_reader::collect_upload_targets_for_channel(
        &security_policy,
        own_sync_fe.as_ref(),
        "card",
    );
    let mut pruned_sent_log_ids: Vec<String> = Vec::new();
    if let Some(card_outcome) = card_sync::sync_card_upload_channel(
        &client,
        state,
        session,
        &ui_prefs,
        &security_policy,
        own_sync_fe.as_ref(),
        &id_ctx,
        force_upload,
        now_secs,
        pw,
        &mut sync_state,
        &mut uploaded_to,
        &mut err_tracker,
    )
    .await
    {
        pruned_sent_log_ids = card_outcome.pruned_sent_log_ids;
        if state.is_generation_current(session.generation) {
            media_sync::gc_orphaned_media_blobs(
                &client,
                state,
                session,
                &id_ctx,
                &card_upload_targets,
                &card_outcome.active_media_blob_ids,
                now_secs,
                &mut sync_state,
                &mut err_tracker,
            )
            .await;
        }
    }

    // 2b. Upload WoT channel
    let wot_upload_outcome = if state.is_generation_current(session.generation) {
        wot_sync::sync_wot_upload_channel(
            &client,
            state,
            session,
            &ui_prefs,
            &security_policy,
            own_sync_fe.as_ref(),
            &id_ctx,
            force_upload,
            now_secs,
            pw,
            &mut sync_state,
            &mut uploaded_to,
            &mut err_tracker,
        )
        .await
    } else {
        wot_sync::WotSyncUploadOutcome::default()
    };

    // 2c. Check revocation.json across own and contact syncs (max once per 24h per (url, drop_pub))
    let revoked_own_syncs = if state.is_generation_current(session.generation) {
        channel_reader::check_revocations(
            &client,
            state,
            session,
            &mut security_policy,
            &mut sync_state,
            now_secs,
            pw,
        )
        .await
    } else {
        Vec::new()
    };

    // 3. Download poll (strictly read/decrypt/delta-collecting; no cross-.await store writes)
    let skip_poll = respect_cooldown == Some(true)
        && force_upload != Some(true)
        && sync_state.last_poll_at.is_some_and(|last| {
            last <= now_secs && now_secs - last < SYNC_MARKET_POLL_COOLDOWN_SECS
        });

    let mut sync_health_updates: Vec<(String, bool)> = Vec::new();
    let mut decoded_card_bundles: Vec<(String, humoco_market::CardBundle)> = Vec::new();
    let mut decoded_wot_packages: Vec<(String, humoco_wot::WotSyncPackage)> = Vec::new();
    let mut decoded_wot_self_snapshots: Vec<wot_sync::VerifiedWotSelfSnapshot> =
        wot_upload_outcome.merged_self_snapshots;

    if !skip_poll && state.is_generation_current(session.generation) {
        let poll = channel_reader::poll_sync_channels(
            &client,
            state,
            session,
            &ui_prefs,
            &security_policy,
            own_sync_fe.as_ref(),
            &id_ctx,
            now_secs,
            pw,
            &mut sync_state,
            &mut err_tracker,
        )
        .await;
        polled_syncs = poll.polled_syncs;
        decrypted_slots = poll.decrypted_slots;
        sync_health_updates = poll.sync_health_updates;
        decoded_card_bundles = poll.decoded_card_bundles;
        decoded_wot_packages = poll.decoded_wot_packages;
        decoded_wot_self_snapshots.extend(poll.decoded_wot_self_snapshots);
    }

    // 4. Atomic Delta-Apply strictly gated by SessionToken: reload fresh stores on commit,
    //    compute all mutations in memory, and commit every modified blob via EncryptedBatchCommit.
    //    If the session was logged out / switched / re-logged in, discard everything cleanly.
    let max_stored_cards = ui_prefs.max_stored_cards.clamp(100, 10_000);
    let committed = state.with_session(session, |service| {
        let latest_sync_state =
            load_store_or_default(service, STORE_MARKET_SYNC, pw).map_err(FrontendError::from)?;
        crate::state::merge_sync_state_3way(
            &baseline_sync_state,
            &mut sync_state,
            &latest_sync_state,
        );

        let mut next_card_store: Option<humoco_market::CardStore> = None;
        let mut next_address_book: Option<crate::models::FrontendAddressBook> = None;
        let mut address_book_changed = false;
        let mut next_security_policy: Option<crate::settings::SecurityPolicy> = None;
        let mut policy_changed = false;
        let mut next_wot_reg: Option<humoco_wot::TrustRegister> = None;
        let mut next_notices_store: Option<crate::models::StoredAppNotices> = None;

        let need_address_book = !decoded_card_bundles.is_empty()
            || !sync_health_updates.is_empty()
            || !decoded_wot_self_snapshots.is_empty();
        if need_address_book {
            let ab = load_store_or_default(service, STORE_ADDRESS_BOOK, pw)
                .map_err(FrontendError::from)?;
            next_address_book = Some(ab);
        }

        if !decoded_card_bundles.is_empty() || !pruned_sent_log_ids.is_empty() {
            let mut fresh_store = load_store_or_default(service, STORE_MARKET_CARDS, pw)
                .map_err(FrontendError::from)?;
            let mut store_dirty = false;
            if !decoded_card_bundles.is_empty() {
                let ab_ref = next_address_book
                    .as_mut()
                    .expect("address book preloaded for card bundle commit");
                for (read_url, bundle) in decoded_card_bundles {
                    let (c_cnt, t_cnt, a_cnt) = card_sync::import_decrypted_card_bundle(
                        bundle,
                        &read_url,
                        now_secs,
                        max_stored_cards,
                        service,
                        &mut fresh_store,
                        &mut sync_state,
                        ab_ref,
                        &mut address_book_changed,
                    );
                    imported_cards += c_cnt;
                    applied_tombstones += t_cnt;
                    new_ads += a_cnt;
                }
                store_dirty = true;
            }
            for uid in &pruned_sent_log_ids {
                if fresh_store.sent_log.remove(uid).is_some() {
                    store_dirty = true;
                }
            }
            if store_dirty {
                next_card_store = Some(fresh_store);
            }
        }

        let need_wot_update = !decoded_wot_packages.is_empty()
            || !decoded_wot_self_snapshots.is_empty()
            || !wot_upload_outcome.committed_receipts.is_empty()
            || !wot_upload_outcome.cleared_drop_urls.is_empty();
        if need_wot_update {
            let mut reg = state
                .load_wot_register(service, pw)
                .map_err(FrontendError::from)?;
            let mut reg_dirty = false;
            for snapshot in &decoded_wot_self_snapshots {
                if wot_sync::merge_remote_wot_self_snapshot(&mut reg, &mut sync_state, snapshot) {
                    reg_dirty = true;
                }
            }
            if reg_dirty {
                if let Some(ref mut ab) = next_address_book {
                    for contact in ab.contacts.values_mut() {
                        if let Ok(can) = crate::state::canonicalize_did(&contact.did) {
                            let new_entry = reg.own_contacts.get(&can);
                            let next_lvl = new_entry.map(|e| e.level);
                            let next_hops = new_entry.map(|e| e.desired_hops);
                            if contact.trust_level != next_lvl || contact.desired_hops != next_hops
                            {
                                contact.trust_level = next_lvl;
                                contact.desired_hops = next_hops;
                                address_book_changed = true;
                            }
                        }
                    }
                }
            }
            for (read_url, pkg) in &decoded_wot_packages {
                let imported = wot_sync::import_decrypted_wot_package(
                    pkg,
                    read_url,
                    now_secs,
                    &mut reg,
                    &mut err_tracker.errors,
                );
                imported_wot_lists += imported;
                if imported > 0 {
                    reg_dirty = true;
                }
            }
            for receipt in wot_upload_outcome.committed_receipts {
                reg.commit_drop_sync_receipt(receipt, now_secs);
                reg_dirty = true;
            }
            for url in wot_upload_outcome.cleared_drop_urls {
                if reg.drop_sent_log.remove(&url).is_some() {
                    reg_dirty = true;
                }
            }
            if reg.own_list_dirty {
                state
                    .ensure_wot_list_signed(service, &mut reg)
                    .map_err(FrontendError::from)?;
                reg_dirty = true;
            }
            if reg_dirty {
                next_wot_reg = Some(reg);
            }
        }

        if !sync_health_updates.is_empty() {
            let mut policy = state
                .get_or_load_security_policy(service, pw)
                .map_err(FrontendError::from)?;
            let ab_ref = next_address_book
                .as_mut()
                .expect("address book preloaded for health updates");
            let (ab_dirty, pol_dirty) = crate::state::apply_contact_sync_health_batch(
                ab_ref,
                Some(&mut policy),
                &sync_health_updates,
                now_secs,
            );
            let mut public_updates: Vec<(String, bool)> = Vec::new();
            for ps in &policy.public_syncs {
                if !ps.enabled
                    || crate::services::sync_endpoints::is_endpoint_revoked(&ps.status)
                    || ps.status.trim().eq_ignore_ascii_case("pending_auth")
                    || ps.authorized_channels.is_empty()
                {
                    continue;
                }
                let ps_write = normalize_sync_url(&ps.write_url);
                let ps_read = normalize_sync_url(&ps.read_url);
                let matching: Vec<bool> = sync_health_updates
                    .iter()
                    .filter_map(|(url, ok)| {
                        let target = normalize_sync_url(url);
                        if !target.is_empty() && (target == ps_read || target == ps_write) {
                            Some(*ok)
                        } else {
                            None
                        }
                    })
                    .collect();
                if matching.is_empty() {
                    continue;
                }
                let probe_key = card_sync::canonical_own_sync_probe_key(&ps.write_url);
                if !probe_key.is_empty() {
                    public_updates.push((probe_key, !matching.iter().any(|ok| *ok)));
                }
            }
            state.update_public_sync_reachability(service, &public_updates, Some(&policy));
            address_book_changed |= ab_dirty;
            if pol_dirty {
                policy_changed = true;
                next_security_policy = Some(policy);
            }
        }

        let any_poll_succeeded = sync_health_updates.iter().any(|(_, ok)| *ok);
        let mut market_notices = Vec::new();
        if imported_cards > 0 || new_ads > 0 {
            market_notices.push(FrontendAppNotice {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "market".to_string(),
                created_at: now_secs,
                read: false,
                imported_payments: 0,
                imported_receipts: 0,
                imported_signatures: 0,
                new_sign_requests: 0,
                new_wot_handshakes: 0,
                new_message_threads: 0,
                new_thread_messages: 0,
                imported_cards,
                new_ads,
                counterparty_name: None,
                thread_id: None,
            });
        }
        let last_sync_ts = if uploaded_to > 0 || any_poll_succeeded {
            Some(now_secs)
        } else {
            None
        };
        if last_sync_ts.is_some() || !market_notices.is_empty() {
            let mut notices_store = load_store_or_default(service, STORE_APP_NOTICES, pw)
                .map_err(FrontendError::from)?;
            crate::state::apply_app_notices_update(
                &mut notices_store,
                last_sync_ts,
                market_notices,
            );
            next_notices_store = Some(notices_store);
        }

        let card_store_for_prune = next_card_store.clone();
        let mut batch = ProfileBatchCommit::new();
        if let Some(store) = next_card_store {
            batch.card_store(store);
        }
        if let Some(reg) = next_wot_reg {
            batch.wot(reg);
        }
        if address_book_changed {
            if let Some(ab) = next_address_book {
                batch.contacts(ab);
            }
        }
        if policy_changed {
            if let Some(pol) = next_security_policy {
                batch.security_policy(pol);
            }
        }
        if let Some(notices) = next_notices_store {
            batch.app_notices(notices);
        }
        if sync_state != latest_sync_state {
            batch.sync_state(sync_state);
        }
        batch
            .commit(state, service, pw)
            .map_err(FrontendError::from)?;
        if let Some(ref store) = card_store_for_prune {
            let _ =
                crate::services::market_service::prune_media_cache(service, store, now_secs, pw);
        }
        Ok(())
    })?;

    if committed.is_none() {
        return Ok(FrontendMarketSyncResult {
            status: MarketSyncStatus::SessionSuperseded,
            uploaded_to: 0,
            polled_syncs: 0,
            decrypted_slots: 0,
            imported_cards: 0,
            applied_tombstones: 0,
            new_ads: 0,
            imported_wot_lists: 0,
            errors: Vec::new(),
            retry_after_secs: None,
            revoked_own_syncs: Vec::new(),
        });
    }

    // Release market_op_lock before running follow-up discovery probes to prevent lock contention/stalls
    let active_write_count = crate::services::sync_endpoints::resolve_all_sync_candidates(
        &security_policy,
        own_sync_fe.as_ref(),
        &[],
    )
    .into_iter()
    .filter(|c| {
        c.active_rank.is_some()
            && c.kind != crate::services::sync_endpoints::SyncEndpointKind::Public
    })
    .count();
    if imported_wot_lists > 0 && state.is_generation_current(session.generation) {
        admin::refresh_own_admin_members_locked(&client, state, session, pw, &mut err_tracker)
            .await;
    }
    drop(_market_guard);

    if imported_cards > 0
        && active_write_count < humoco_market::MAX_CARD_DROPS
        && state.is_generation_current(session.generation)
    {
        let _ = card_sync::probe_contact_syncs_with_session(session, false, pw, state).await;
    }

    let status = if skip_poll && uploaded_to == 0 {
        MarketSyncStatus::SkippedCooldown
    } else {
        MarketSyncStatus::Completed
    };

    Ok(FrontendMarketSyncResult {
        status,
        uploaded_to,
        polled_syncs,
        decrypted_slots,
        imported_cards,
        applied_tombstones,
        new_ads,
        imported_wot_lists,
        errors: err_tracker.errors,
        retry_after_secs: err_tracker.max_retry_after_secs,
        revoked_own_syncs,
    })
}

pub fn get_sync_overview_status_impl(
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendSyncOverviewStatus, FrontendError> {
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);

    let own_unreachable =
        state.read_cache_slot_for_service(&service, |c| &c.own_sync_unreachable_url);
    let unreachable_public = state
        .read_caches_for_service(&service, |c| c.unreachable_public_sync_urls.clone())
        .unwrap_or_default();

    let (security_policy, own_desc_opt, contacts, sync_state) =
        if pw.is_some() || service.is_session_active() {
            let security_policy = state
                .get_or_load_security_policy(&mut service, pw)
                .map_err(FrontendError::from)?;
            let admin_opt = admin::load_stored_sync_admin_opt(&mut service, pw)?;
            let own_desc_opt = crate::state::active_own_sync_descriptor(admin_opt.as_ref());
            let contacts = state
                .load_contacts(&mut service, pw)
                .map_err(FrontendError::from)?;
            let sync_state = state
                .load_sync_state_or_cached(&mut service, pw)
                .map_err(FrontendError::from)?;
            (security_policy, own_desc_opt, contacts, Some(sync_state))
        } else {
            // timeout == 0 graceful cache fallback
            let security_policy = state
                .read_cache_slot_for_service(&service, |c| &c.security_policy)
                .unwrap_or_default();
            let own_desc_opt = state
                .read_cache_slot_for_service(&service, |c| &c.own_sync_descriptor)
                .flatten();
            let contacts = state
                .read_cache_slot_for_service(&service, |c| &c.contacts)
                .map(|ab| ab.contacts.into_values().collect())
                .unwrap_or_default();
            let sync_state = state.read_cache_slot_for_service(&service, |c| &c.sync_state);
            (security_policy, own_desc_opt, contacts, sync_state)
        };

    let disabled_set: HashSet<String> = security_policy
        .disabled_sync_urls
        .iter()
        .map(|u| normalize_sync_url(u))
        .filter(|u| !u.is_empty())
        .collect();
    let is_own_disabled = own_desc_opt.as_ref().is_some_and(|d| {
        let nw = normalize_sync_url(&d.write_url);
        let nr = normalize_sync_url(&d.read_url);
        (!nw.is_empty() && disabled_set.contains(&nw))
            || (!nr.is_empty() && disabled_set.contains(&nr))
    });
    let is_own_unreachable = own_desc_opt.as_ref().is_some_and(|d| {
        !d.write_url.is_empty()
            && !is_own_disabled
            && own_unreachable.as_deref()
                == Some(card_sync::canonical_own_sync_probe_key(&d.write_url).as_str())
    });
    let has_own_sync = own_desc_opt
        .as_ref()
        .is_some_and(|d| !d.write_url.is_empty() && !is_own_disabled && !is_own_unreachable);
    let pending_own_sync = own_desc_opt
        .as_ref()
        .is_some_and(|d| d.write_url.is_empty());
    let norm_own_read_url = own_desc_opt
        .as_ref()
        .map(|d| normalize_sync_url(&d.read_url))
        .unwrap_or_default();

    let friend_syncs = security_policy
        .market_selected_syncs
        .iter()
        .filter(|d| {
            !crate::services::sync_endpoints::is_url_in_disabled_set(&disabled_set, d)
                && normalize_sync_url(&d.read_url) != norm_own_read_url
                && !d.read_url.is_empty()
                && !d.drop_pub.is_empty()
                && d.fail_count == 0
                && d.status == "active"
        })
        .count();

    let active_public_syncs: Vec<&crate::settings::StoredPublicSync> = security_policy
        .public_syncs
        .iter()
        .filter(|d| {
            let nw = normalize_sync_url(&d.write_url);
            let nr = normalize_sync_url(&d.read_url);
            let paused = (!nw.is_empty() && disabled_set.contains(&nw))
                || (!nr.is_empty() && disabled_set.contains(&nr));
            d.enabled
                && !paused
                && !crate::services::sync_endpoints::is_endpoint_revoked(&d.status)
                && !d.status.trim().eq_ignore_ascii_case("pending_auth")
                && !d.authorized_channels.is_empty()
        })
        .collect();

    let public_unreachable_count = active_public_syncs
        .iter()
        .filter(|d| {
            d.status.eq_ignore_ascii_case("unreachable")
                || unreachable_public
                    .contains(&card_sync::canonical_own_sync_probe_key(&d.write_url))
        })
        .count();

    let public_syncs = active_public_syncs
        .len()
        .saturating_sub(public_unreachable_count);

    let pending_public_syncs = security_policy
        .public_syncs
        .iter()
        .filter(|d| {
            !crate::services::sync_endpoints::is_endpoint_revoked(&d.status)
                && d.authorized_channels.is_empty()
        })
        .count();

    let mut pending_keys = HashSet::new();
    for c in &contacts {
        for ep in &c.syncs {
            if ep.status == "pending_auth" {
                let key = sync_endpoint_key(ep);
                if !key.is_empty() {
                    pending_keys.insert(key);
                }
            }
        }
    }
    for sel in &security_policy.market_selected_syncs {
        if sel.status == "pending_auth" {
            let key = sync_endpoint_key(sel);
            if !key.is_empty() {
                pending_keys.insert(key);
            }
        }
    }
    let pending_auth_count = pending_keys.len();

    let failing_count = security_policy
        .market_selected_syncs
        .iter()
        .filter(|d| {
            !crate::services::sync_endpoints::is_url_in_disabled_set(&disabled_set, d)
                && (d.fail_count > 0 || d.status == "unreachable")
        })
        .count()
        + usize::from(is_own_unreachable)
        + public_unreachable_count;

    let connected_count = (if has_own_sync { 1 } else { 0 }) + friend_syncs + public_syncs;
    let pending_count = (if pending_own_sync { 1 } else { 0 }) + pending_public_syncs;

    let last_sync_at = if connected_count > 0 || failing_count > 0 {
        sync_state.and_then(|s| s.last_upload_at.into_iter().chain(s.last_poll_at).max())
    } else {
        None
    };

    let is_starter_only = !has_own_sync
        && friend_syncs == 0
        && public_syncs > 0
        && active_public_syncs.iter().all(|d| d.is_starter_sync);
    let starter_backup_ttl_days = if is_starter_only {
        active_public_syncs
            .iter()
            .filter(|d| d.is_starter_sync)
            .map(|d| d.backup_ttl_days.unwrap_or(90))
            .min()
    } else {
        None
    };
    let mut active_quota_keys: HashSet<String> = HashSet::new();
    if let Some(ref own) = own_desc_opt {
        let own_key = card_sync::canonical_own_sync_probe_key(&own.write_url);
        if !own_key.is_empty() && !disabled_set.contains(&normalize_sync_url(&own.write_url)) {
            active_quota_keys.insert(own_key);
        }
    }
    for pd in &security_policy.public_syncs {
        if pd.enabled
            && !crate::services::sync_endpoints::is_endpoint_revoked(&pd.status)
            && !disabled_set.contains(&normalize_sync_url(&pd.write_url))
        {
            let k = card_sync::canonical_own_sync_probe_key(&pd.write_url);
            if !k.is_empty() {
                active_quota_keys.insert(k);
            }
        }
    }
    for contact in &contacts {
        for sd in &contact.syncs {
            if !sd.write_url.trim().is_empty()
                && !crate::services::sync_endpoints::is_endpoint_revoked(&sd.status)
                && !disabled_set.contains(&normalize_sync_url(&sd.write_url))
            {
                let k = card_sync::canonical_own_sync_probe_key(&sd.write_url);
                if !k.is_empty() {
                    active_quota_keys.insert(k);
                }
            }
        }
    }
    let mut quota_hosts: Vec<String> = state
        .quota_exceeded_sync_urls()
        .into_iter()
        .filter(|u| active_quota_keys.contains(u))
        .filter_map(|u| {
            reqwest::Url::parse(&u)
                .ok()
                .and_then(|parsed| parsed.host_str().map(|h| h.to_ascii_lowercase()))
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    quota_hosts.sort();

    Ok(FrontendSyncOverviewStatus {
        connected_count,
        pending_count,
        friend_syncs,
        public_syncs,
        has_own_sync,
        last_sync_at,
        pending_auth_count,
        failing_count,
        is_starter_only,
        quota_exceeded_hosts: quota_hosts,
        starter_backup_ttl_days,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::models::{
        CardFieldVisibility, FrontendAdInput, FrontendContact, FrontendMemberPolicyDto,
        FrontendSaveMyMarketProfileRequest, FrontendSyncAdminUpdateRequest, FrontendSyncDescriptor,
        FrontendUserProfile,
    };
    use crate::services::common::get_wallet_master_seed;
    use crate::services::market_service::{
        get_market_view_impl, save_my_market_profile_impl, set_card_published_impl, upsert_ad_impl,
    };
    use crate::services::settings_service::apply_reach_preset_impl;
    use crate::state::{canonicalize_did, StoredSyncState};
    use crate::test_support::*;

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wallet_did(state: &AppState) -> String {
        let s = state.service.lock().unwrap();
        s.with_wallet(|w| w.get_user_id().to_string()).unwrap()
    }

    fn make_contact(
        did: String,
        name: &str,
        trust_level: u8,
        syncs: Vec<FrontendSyncDescriptor>,
    ) -> FrontendContact {
        FrontendContact {
            did,
            profile: FrontendUserProfile {
                first_name: Some(name.to_string()),
                ..Default::default()
            },
            tags: vec![],
            added_at: "2026-01-01T00:00:00Z".to_string(),
            notes: None,
            trust_level: Some(trust_level),
            desired_hops: Some(3),
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs,
            cosigner_veto_pub: None,
        }
    }

    fn save_contact_for(state: &AppState, password: &str, contact: FrontendContact) {
        let mut s = state.service.lock().unwrap();
        state.save_contact(&mut s, contact, Some(password)).unwrap();
    }

    fn select_sync_target(
        state: &AppState,
        password: &str,
        desc: FrontendSyncDescriptor,
        wot_share: Option<bool>,
    ) {
        let mut s = state.service.lock().unwrap();
        state
            .mutate_security_policy(&mut s, Some(password), |policy| {
                policy.market_selected_syncs = vec![desc];
            })
            .unwrap();
        if let Some(share) = wot_share {
            state
                .mutate_ui_preferences(&mut s, Some(password), |prefs| {
                    prefs.wot_share_via_sync = share;
                })
                .unwrap();
        }
    }

    async fn setup_finalized_server(
        state: &AppState,
        password: &str,
        policy: Option<FrontendMemberPolicyDto>,
        max_members: Option<usize>,
        max_total_mb: Option<usize>,
    ) -> (
        crate::models::FrontendSyncSetupDraft,
        MockSyncServer,
        crate::models::FrontendSyncAdminStatus,
    ) {
        let draft = prepare_sync_setup_impl(
            policy,
            max_members,
            max_total_mb,
            None,
            None,
            Some(password.to_string()),
            state,
        )
        .unwrap();
        let server =
            MockSyncServer::start(draft.data_dir.clone(), draft.admin_pubkey.clone()).await;
        let status = finalize_sync_setup_impl(
            server.base_url.clone(),
            None,
            Some(password.to_string()),
            state,
        )
        .await
        .unwrap();
        (draft, server, status)
    }

    async fn sync_market_ok(
        state: &AppState,
        force_upload: bool,
        password: &str,
    ) -> FrontendMarketSyncResult {
        let res = sync_market_channels_impl(
            Some(true),
            Some(force_upload),
            Some(password.to_string()),
            state,
        )
        .await
        .unwrap();
        assert_eq!(res.status, MarketSyncStatus::Completed);
        assert!(
            res.errors.is_empty(),
            "unexpected sync errors: {:?}",
            res.errors
        );
        res
    }

    fn load_card_store(state: &AppState, password: &str) -> humoco_market::CardStore {
        let mut s = state.service.lock().unwrap();
        crate::state::load_store_or_default(
            &mut s,
            crate::state::STORE_MARKET_CARDS,
            Some(password),
        )
        .unwrap()
    }

    async fn setup_phase3_bob_profile_and_public_sync(
        bob_state: &AppState,
        finalize_desc: &FrontendSyncDescriptor,
        l1_did: &str,
        password: &str,
    ) -> MockSyncServer {
        let server_e = MockSyncServer::start(
            "d-server-e".to_string(),
            "2222222222222222222222222222222222222222222222222222222222222222".to_string(),
        )
        .await;
        let server_e_url = format!("{}/sync.php", server_e.base_url);
        let e_info =
            probe_public_sync_impl(server_e_url.clone(), Some(password.to_string()), bob_state)
                .await
                .unwrap();
        assert_eq!(e_info.access_pubkey.len(), 64);
        server_e.members.lock().unwrap().push(e_info.access_pubkey);

        save_public_sync_impl(
            server_e_url,
            format!("{}/d-server-e", server_e.base_url),
            e_info.drop_pub,
            None,
            true,
            Some(password.to_string()),
            bob_state,
        )
        .await
        .unwrap();

        let selected = set_selected_upload_syncs_impl(
            vec![finalize_desc.clone()],
            Some(password.to_string()),
            bob_state,
        )
        .await
        .unwrap();
        assert_eq!(selected.len(), 1);

        save_contact_for(
            bob_state,
            password,
            make_contact(l1_did.to_string(), "Reader1", 2, vec![]),
        );
        let save_req = FrontendSaveMyMarketProfileRequest {
            profile: FrontendUserProfile {
                first_name: Some("Bob".to_string()),
                last_name: Some("Baker".to_string()),
                ..Default::default()
            },
            visibility: Default::default(),
            skills: vec![humoco_market::Skill {
                title: "Fresh Bread".to_string(),
                text: Some("Warm and crispy".to_string()),
                pricing: Some("5 M".to_string()),
                is_remote: false,
            }],
            max_hops: 2,
            validity_years: 2,
            allow_inquiries: true,
            published: None,
        };
        save_my_market_profile_impl(save_req, Some(password.to_string()), bob_state).unwrap();
        set_card_published_impl(true, Some(password.to_string()), bob_state)
            .await
            .unwrap();
        server_e
    }

    #[tokio::test]
    async fn test_phase_3_acceptance_criteria_flow() {
        let base_dir = TempDirGuard(temp_test_dir("phase3_flow"));
        let password = "TestPassword123!";
        let alice_state = create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));
        let bob_state = create_test_state(setup_test_app(
            &base_dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        ));
        let charlie_state = create_test_state(setup_test_app(
            &base_dir.0.join("charlie"),
            "Charlie",
            CHARLIE_PHRASE,
            password,
        ));
        let l1_state = create_test_state(setup_test_app(
            &base_dir.0.join("l1"),
            "Reader1",
            READER1_PHRASE,
            password,
        ));
        let l2_state = create_test_state(setup_test_app(
            &base_dir.0.join("l2"),
            "Reader2",
            READER2_PHRASE,
            password,
        ));

        let alice_did = wallet_did(&alice_state);
        let bob_did = wallet_did(&bob_state);
        let charlie_did = wallet_did(&charlie_state);
        let l1_did = wallet_did(&l1_state);

        let policy_dto = Some(FrontendMemberPolicyDto {
            direct_min: 2,
            hop2_enabled: true,
            bridge_min: 2,
            hop2_min: 2,
        });
        let (draft, server_a, finalize_status) =
            setup_finalized_server(&alice_state, password, policy_dto, Some(300), Some(256)).await;
        assert_eq!(finalize_status.data_dir, draft.data_dir);
        assert_eq!(finalize_status.total_member_count, 1);

        let conn_test = test_sync_connection_impl(
            server_a.base_url.clone(),
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();
        assert!(conn_test.success && conn_test.write_ok && conn_test.read_ok);

        save_contact_for(
            &alice_state,
            password,
            make_contact(bob_did.clone(), "Bob", 2, vec![]),
        );
        save_contact_for(
            &bob_state,
            password,
            make_contact(charlie_did.clone(), "Charlie", 2, vec![]),
        );
        let bob_sd_jwt = {
            let mut s = bob_state.service.lock().unwrap();
            let mut reg = bob_state
                .get_or_load_wot_register(&mut s, Some(password))
                .unwrap();
            bob_state.ensure_wot_list_signed(&mut s, &mut reg).unwrap();
            reg.own_signed_list.unwrap()
        };
        {
            let mut s = alice_state.service.lock().unwrap();
            let mut reg = alice_state
                .get_or_load_wot_register(&mut s, Some(password))
                .unwrap();
            reg.raw_list_store
                .insert(canonicalize_did(&bob_did).unwrap(), bob_sd_jwt);
            alice_state
                .save_wot_register(&mut s, &reg, Some(password))
                .unwrap();
        }

        let updated_status = update_sync_admin_config_impl(
            FrontendSyncAdminUpdateRequest::default(),
            true,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();
        assert_eq!(updated_status.total_member_count, 3);
        assert_eq!(server_a.members.lock().unwrap().len(), 3);
        {
            let mut s = alice_state.service.lock().unwrap();
            let admin_cfg = admin::load_stored_sync_admin_opt(&mut s, Some(password))
                .unwrap()
                .unwrap();
            let (stats, _) = compute_admin_sync_members_with_stats(
                &alice_state,
                &mut s,
                &admin_cfg,
                "card",
                Some(password),
            )
            .unwrap();
            assert_eq!(stats.direct_count, 2);
            assert_eq!(stats.hop2_count, 1);
        }

        save_contact_for(
            &charlie_state,
            password,
            FrontendContact {
                trust_level: Some(1),
                desired_hops: Some(2),
                ..make_contact(
                    alice_did.clone(),
                    "Alice",
                    1,
                    vec![finalize_status.descriptor.clone()],
                )
            },
        );
        let probe_results =
            probe_contact_syncs_impl(false, Some(password.to_string()), &charlie_state)
                .await
                .unwrap();
        assert!(!probe_results.is_empty(), "Charlie should probe Server A");
        let charlie_discovered =
            discover_available_syncs_impl(Some(password.to_string()), &charlie_state)
                .await
                .unwrap();
        assert_eq!(charlie_discovered.len(), 1);
        assert!(charlie_discovered[0].is_authorized);

        let server_e = setup_phase3_bob_profile_and_public_sync(
            &bob_state,
            &finalize_status.descriptor,
            &l1_did,
            password,
        )
        .await;
        let bob_sync =
            sync_market_channels_impl(None, Some(true), Some(password.to_string()), &bob_state)
                .await
                .unwrap();
        assert_eq!(bob_sync.uploaded_to, 4);
        assert_eq!(server_a.slots.lock().unwrap().len(), 2);
        assert_eq!(server_e.slots.lock().unwrap().len(), 2);

        save_contact_for(
            &l1_state,
            password,
            make_contact(
                bob_did.clone(),
                "Bob",
                2,
                vec![finalize_status.descriptor.clone()],
            ),
        );
        let l1_sync = sync_market_channels_impl(None, None, Some(password.to_string()), &l1_state)
            .await
            .unwrap();
        assert_eq!(l1_sync.decrypted_slots, 2);
        assert_eq!(l1_sync.imported_cards, 1);
        assert_eq!(l1_sync.imported_wot_lists, 1);

        let l1_market = get_market_view_impl(Some(password.to_string()), &l1_state).unwrap();
        let can_bob_did = canonicalize_did(&bob_did).unwrap();
        let bob_person = l1_market
            .people
            .iter()
            .find(|p| p.did == can_bob_did)
            .expect("Bob should be in L1 market view");
        assert!(bob_person.sources.iter().any(|s| {
            matches!(s, crate::models::FrontendEntrySource::Sync { read_url } if *read_url == finalize_status.descriptor.read_url)
        }));

        select_sync_target(
            &l2_state,
            password,
            finalize_status.descriptor.clone(),
            None,
        );
        let l2_sync = sync_market_channels_impl(None, None, Some(password.to_string()), &l2_state)
            .await
            .unwrap();
        assert_eq!(l2_sync.decrypted_slots, 0);
        assert_eq!(l2_sync.imported_cards, 0);

        let bob_stealth_pk_a = {
            let mut s = alice_state.service.lock().unwrap();
            let seed = get_wallet_master_seed(&mut s, Some(password)).unwrap();
            let (admin_sk, _, _) = humoco_market::derive_drop_admin_keypair(&seed, 0);
            let bob_vk = human_money_core::crypto::get_pubkey_from_user_id(&bob_did).unwrap();
            humoco_market::derive_member_stealth_pubkey_admin(&admin_sk, &bob_vk).unwrap()
        };
        save_contact_for(
            &alice_state,
            password,
            make_contact(bob_did, "Bob", 0, vec![]),
        );
        let revoked_push_status = update_sync_admin_config_impl(
            FrontendSyncAdminUpdateRequest::default(),
            true,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();
        assert_eq!(revoked_push_status.total_member_count, 1);

        let slots_a = server_a.slots.lock().unwrap();
        assert!(!server_a.members.lock().unwrap().contains(&bob_stealth_pk_a));
        for ext in [".card", ".card_delta", ".wot"] {
            assert!(!slots_a.contains_key(&format!("{bob_stealth_pk_a}{ext}")));
        }

        let overview =
            get_sync_overview_status_impl(Some(password.to_string()), &alice_state).unwrap();
        assert!(overview.has_own_sync);
        assert_eq!(overview.connected_count, 1);
        assert_eq!(overview.pending_count, 0);
    }

    #[test]
    fn test_get_sync_overview_status_pending_vs_connected() {
        let base_dir_guard = TempDirGuard(temp_test_dir("overview_status"));
        let base_dir = &base_dir_guard.0;
        let password = "TestPassword123!";
        let service = setup_test_app(&base_dir.join("user"), "User", ALICE_PHRASE, password);
        let state = create_test_state(service);

        // 1. Initial state: Disconnected
        let initial = get_sync_overview_status_impl(Some(password.to_string()), &state).unwrap();
        assert_eq!(initial.connected_count, 0);
        assert_eq!(initial.pending_count, 0);
        assert_eq!(initial.public_syncs, 0);

        // 2. Add public drop with empty authorized_channels (pending / unauthorized)
        {
            let mut s = state.service.lock().unwrap();
            state
                .mutate_security_policy(&mut s, Some(password), |policy| {
                    policy.public_syncs.push(crate::settings::StoredPublicSync {
                        write_url: "https://sync.example.com/sync.php".to_string(),
                        read_url: "https://sync.example.com/data".to_string(),
                        drop_pub: "a".repeat(64),
                        register_url: None,
                        access_pubkey: "b".repeat(64),
                        enabled: false,
                        authorized_channels: vec![],
                        ..Default::default()
                    });
                })
                .unwrap();
        }

        let pending_overview =
            get_sync_overview_status_impl(Some(password.to_string()), &state).unwrap();
        assert_eq!(pending_overview.connected_count, 0);
        assert_eq!(pending_overview.pending_count, 1);
        assert_eq!(pending_overview.public_syncs, 0);

        // 3. Mark public drop as authorized and enabled
        {
            let mut s = state.service.lock().unwrap();
            state
                .mutate_security_policy(&mut s, Some(password), |policy| {
                    policy.public_syncs[0].enabled = true;
                    policy.public_syncs[0].authorized_channels =
                        vec!["card".to_string(), "wot".to_string()];
                })
                .unwrap();
        }

        let connected_overview =
            get_sync_overview_status_impl(Some(password.to_string()), &state).unwrap();
        assert_eq!(connected_overview.connected_count, 1);
        assert_eq!(connected_overview.pending_count, 0);
        assert_eq!(connected_overview.public_syncs, 1);
    }

    #[tokio::test]
    async fn test_probe_contact_syncs_lifecycle_and_auto_activation() {
        let base_dir = TempDirGuard(temp_test_dir("probe_lifecycle"));
        let password = "TestPassword123!";
        let bob_state = create_test_state(setup_test_app(
            &base_dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        ));

        let server_admin_pub = crate::test_support::test_ed25519_pub_hex(0x11);
        let server =
            MockSyncServer::start("alice_data".to_string(), server_admin_pub.clone()).await;

        {
            let mut s = bob_state.service.lock().unwrap();
            assert!(bob_state
                .load_security_policy(&mut s, Some(password))
                .unwrap()
                .market_selected_syncs
                .is_empty());
        }

        let alice_did = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
        let unverified_sync = FrontendSyncDescriptor {
            write_url: format!("{}/sync.php", server.base_url),
            status: "unverified".to_string(),
            ..Default::default()
        };
        save_contact_for(
            &bob_state,
            password,
            make_contact(alice_did.to_string(), "Alice", 2, vec![unverified_sync]),
        );

        let probed = probe_contact_syncs_impl(false, Some(password.to_string()), &bob_state)
            .await
            .unwrap();
        assert_eq!(probed.len(), 1);
        assert_eq!(probed[0].status, "pending_auth");
        assert_eq!(probed[0].drop_pub, server_admin_pub);
        let initial_probed_at = probed[0]
            .last_probed_at
            .expect("pending probe must record last_probed_at");
        assert!(initial_probed_at > 0);
        {
            let mut s = bob_state.service.lock().unwrap();
            assert!(bob_state
                .load_security_policy(&mut s, Some(password))
                .unwrap()
                .market_selected_syncs
                .is_empty());
        }

        let reprobed = probe_contact_syncs_impl(false, Some(password.to_string()), &bob_state)
            .await
            .unwrap();
        assert_eq!(reprobed[0].status, "pending_auth");
        assert_eq!(reprobed[0].last_probed_at, Some(initial_probed_at));

        let bob_signing_key = {
            let s = bob_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_w, id| id.signing_key.clone())
                .unwrap()
        };
        let stealth_pk =
            humoco_market::derive_member_stealth_pubkey(&bob_signing_key, &server_admin_pub)
                .unwrap();
        server.members.lock().unwrap().push(stealth_pk);

        let active_probed = probe_contact_syncs_impl(true, Some(password.to_string()), &bob_state)
            .await
            .unwrap();
        assert_eq!(active_probed.len(), 1);
        assert_eq!(active_probed[0].status, "active");
        {
            let mut s = bob_state.service.lock().unwrap();
            let policy = bob_state
                .load_security_policy(&mut s, Some(password))
                .unwrap();
            assert_eq!(policy.market_selected_syncs.len(), 1);
            assert_eq!(policy.market_selected_syncs[0].status, "active");
            assert_eq!(policy.market_selected_syncs[0].drop_pub, server_admin_pub);
        }

        let charlie_did = setup_test_app(
            &base_dir.0.join("charlie"),
            "Charlie",
            CHARLIE_PHRASE,
            password,
        )
        .with_wallet(|w| w.get_user_id().to_string())
        .unwrap();
        let unreachable_sync = FrontendSyncDescriptor {
            write_url: "http://127.0.0.1:9/sync.php".to_string(),
            status: "unverified".to_string(),
            ..Default::default()
        };
        save_contact_for(
            &bob_state,
            password,
            make_contact(charlie_did, "Charlie", 1, vec![unreachable_sync]),
        );

        let all_probed = probe_contact_syncs_impl(true, Some(password.to_string()), &bob_state)
            .await
            .unwrap();
        let unreach = all_probed
            .iter()
            .find(|s| s.write_url.contains(":9/sync.php"))
            .unwrap();
        assert_eq!(unreach.status, "unreachable");
        assert_eq!(unreach.fail_count, 1);
        let unreach_probed_at = unreach
            .last_probed_at
            .expect("unreachable probe must record last_probed_at timestamp");
        assert!(unreach_probed_at > 0);
    }

    #[tokio::test]
    async fn test_local_validation_error_does_not_penalize_contact_sync_health() {
        let base_dir = TempDirGuard(temp_test_dir("local_val_no_health_penalty"));
        let password = "TestPassword123!";
        let bob_service = setup_test_app(&base_dir.0.join("bob"), "Bob", BOB_PHRASE, password);
        let bob_state = create_test_state(bob_service);
        let charlie_service = setup_test_app(
            &base_dir.0.join("charlie"),
            "Charlie",
            CHARLIE_PHRASE,
            password,
        );
        let charlie_did = charlie_service
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let placeholder_sync = FrontendSyncDescriptor {
            write_url: "https://contact.example.org/sync.php".to_string(),
            read_url: "https://contact.example.org/d-test".to_string(),
            slot_id: None,
            drop_pub: String::new(),
            last_seen_at: Some(1_700_000_000),
            last_error_at: None,
            fail_count: 0,
            status: "active".to_string(),
            last_probed_at: None,
            ..Default::default()
        };
        let charlie_contact = FrontendContact {
            did: charlie_did.clone(),
            profile: FrontendUserProfile::default(),
            tags: vec![],
            added_at: chrono::Utc::now().to_rfc3339(),
            notes: None,
            trust_level: Some(1),
            desired_hops: Some(1),
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![placeholder_sync],
            cosigner_veto_pub: None,
        };
        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .save_contact(&mut s, charlie_contact, Some(password))
                .unwrap();
            let mut ab: crate::models::FrontendAddressBook = crate::state::load_store_or_default(
                &mut s,
                crate::state::STORE_ADDRESS_BOOK,
                Some(password),
            )
            .unwrap();
            let ep = &mut ab.contacts.get_mut(&charlie_did).unwrap().syncs[0];
            ep.write_url = "http://10.255.255.1/sync.php".to_string();
            ep.read_url = "http://10.255.255.1/d-test".to_string();
            let mut batch = crate::state::ProfileBatchCommit::new();
            batch.contacts(ab);
            batch.commit(&bob_state, &mut s, Some(password)).unwrap();
        }

        let probed = probe_contact_syncs_impl(true, Some(password.to_string()), &bob_state)
            .await
            .unwrap();
        assert_eq!(probed.len(), 1);
        assert_eq!(probed[0].status, "active");
        assert_eq!(probed[0].fail_count, 0);

        let ab: crate::models::FrontendAddressBook = {
            let mut s = bob_state.service.lock().unwrap();
            crate::state::load_store_or_default(
                &mut s,
                crate::state::STORE_ADDRESS_BOOK,
                Some(password),
            )
            .unwrap()
        };
        let saved_ep = &ab.contacts[&charlie_did].syncs[0];
        assert_eq!(
            saved_ep.status, "active",
            "Local SSRF/URL validation error must not mark server unreachable"
        );
        assert_eq!(saved_ep.fail_count, 0);
        assert!(saved_ep.last_probed_at.is_none());
    }

    #[tokio::test]
    async fn test_probe_contact_syncs_healthy_sync_probes_unverified_once_without_reprobing_pending(
    ) {
        let base_dir_guard = TempDirGuard(temp_test_dir("healthy_probe_unverified"));
        let base_dir = &base_dir_guard.0;
        let password = "TestPassword123!";
        let bob_service = setup_test_app(&base_dir.join("bob"), "Bob", BOB_PHRASE, password);
        let bob_state = create_test_state(bob_service);

        let server_admin_pub = crate::test_support::test_ed25519_pub_hex(0x22);
        let server =
            MockSyncServer::start("server_data".to_string(), server_admin_pub.clone()).await;

        // 1. Give Bob 3 active, healthy syncs in settings so full Top-3 redundancy is met
        let mk_healthy = |url: &str, pk_byte: u8| FrontendSyncDescriptor {
            write_url: format!("{}/sync.php", url),
            read_url: format!("{}/read", url),
            slot_id: None,
            drop_pub: crate::test_support::test_ed25519_pub_hex(pk_byte),
            last_seen_at: Some(chrono::Utc::now().timestamp() as u64),
            last_error_at: None,
            fail_count: 0,
            status: "active".to_string(),
            last_probed_at: Some(chrono::Utc::now().timestamp() as u64),
            ..Default::default()
        };
        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .mutate_security_policy(&mut s, Some(password), |policy| {
                    policy
                        .market_selected_syncs
                        .push(mk_healthy("https://h1.example.com", 0x23));
                    policy
                        .market_selected_syncs
                        .push(mk_healthy("https://h2.example.com", 0x25));
                    policy
                        .market_selected_syncs
                        .push(mk_healthy("https://h3.example.com", 0x26));
                })
                .unwrap();
        }

        // 2. Add Alice contact with an already-probed "pending_auth" sync
        let alice_did = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
        let pending_sync = FrontendSyncDescriptor {
            write_url: "http://127.0.0.1:9/pending.php".to_string(),
            read_url: "http://127.0.0.1:9/pending_read".to_string(),
            slot_id: None,
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x24),
            last_seen_at: None,
            last_error_at: None,
            fail_count: 0,
            status: "pending_auth".to_string(),
            last_probed_at: Some(1000),
            ..Default::default()
        };

        // 3. Add Charlie contact with a newly added "unverified" sync (last_probed_at == None, read_url == "")
        let charlie_service = setup_test_app(
            &base_dir.join("charlie"),
            "Charlie",
            CHARLIE_PHRASE,
            password,
        );
        let charlie_did = charlie_service
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let unverified_sync = FrontendSyncDescriptor {
            write_url: format!("{}/sync.php", server.base_url),
            read_url: String::new(),
            slot_id: None,
            drop_pub: String::new(),
            last_seen_at: None,
            last_error_at: None,
            fail_count: 0,
            status: "unverified".to_string(),
            last_probed_at: None,
            ..Default::default()
        };

        let alice_contact = FrontendContact {
            did: alice_did.to_string(),
            profile: FrontendUserProfile::default(),
            tags: vec![],
            added_at: chrono::Utc::now().to_rfc3339(),
            notes: None,
            trust_level: Some(2),
            desired_hops: Some(1),
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![pending_sync],
            cosigner_veto_pub: None,
        };
        let charlie_contact = FrontendContact {
            did: charlie_did.to_string(),
            profile: FrontendUserProfile::default(),
            tags: vec![],
            added_at: chrono::Utc::now().to_rfc3339(),
            notes: None,
            trust_level: Some(2),
            desired_hops: Some(1),
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![unverified_sync],
            cosigner_veto_pub: None,
        };
        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .save_contact(&mut s, alice_contact, Some(password))
                .unwrap();
            bob_state
                .save_contact(&mut s, charlie_contact, Some(password))
                .unwrap();
        }

        // 4. Probe with force=false.
        // Even though Bob already has a healthy sync, Charlie's unverified sync MUST be probed once!
        // Meanwhile, Alice's already-probed pending_auth sync must NOT be re-probed (retaining last_probed_at == 1000).
        let probed = probe_contact_syncs_impl(false, Some(password.to_string()), &bob_state)
            .await
            .unwrap();

        let alice_probed = probed
            .iter()
            .find(|s| s.write_url.contains("pending.php"))
            .unwrap();
        assert_eq!(alice_probed.status, "pending_auth");
        assert_eq!(
            alice_probed.last_probed_at,
            Some(1000),
            "Already probed pending sync should not be re-probed when has_healthy_sync"
        );

        let charlie_probed = probed
            .iter()
            .find(|s| s.write_url.contains(&server.base_url))
            .unwrap();
        assert_ne!(
            charlie_probed.status, "unverified",
            "Newly added unverified sync must be probed"
        );
        assert_eq!(
            charlie_probed.drop_pub, server_admin_pub,
            "Drop pub must be populated from probe info"
        );
        assert!(
            !charlie_probed.read_url.is_empty(),
            "Read URL must be populated from probe info"
        );
        assert!(
            charlie_probed.last_probed_at.is_some(),
            "last_probed_at must be populated"
        );
    }

    #[test]
    fn test_preview_contact_trust_change() {
        let base_dir_guard = TempDirGuard(temp_test_dir("trust_preview"));
        let base_dir = &base_dir_guard.0;
        let password = "TestPassword123!";
        let alice_service =
            setup_test_app(&base_dir.join("alice"), "Alice", ALICE_PHRASE, password);
        let alice_state = create_test_state(alice_service);

        let bob_service = setup_test_app(&base_dir.join("bob"), "Bob", BOB_PHRASE, password);
        let bob_did = bob_service
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        // Prepare drop setup on Alice with direct_min 2
        let draft = prepare_sync_setup_impl(
            Some(FrontendMemberPolicyDto {
                direct_min: 2,
                hop2_enabled: true,
                bridge_min: 2,
                hop2_min: 2,
            }),
            Some(300),
            Some(256),
            None,
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        assert_eq!(draft.admin_pubkey.len(), 64);

        // 1. Initially Bob has no trust level (0)
        let preview_upgrade = preview_contact_trust_change_impl(
            bob_did.clone(),
            2,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        assert!(!preview_upgrade.can_read_my_market_before);
        assert!(preview_upgrade.can_read_my_market_after);
        assert!(!preview_upgrade.can_write_my_sync_before);
        assert!(preview_upgrade.can_write_my_sync_after);
        assert!(!preview_upgrade.can_send_me_post_before);
        assert!(preview_upgrade.can_send_me_post_after);

        // 2. Save Bob with level 2
        {
            let mut s = alice_state.service.lock().unwrap();
            let bob_contact = FrontendContact {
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
                syncs: vec![],
                cosigner_veto_pub: None,
            };
            alice_state
                .save_contact(&mut s, bob_contact, Some(password))
                .unwrap();
        }

        // Preview downgrade to level 0
        let preview_downgrade = preview_contact_trust_change_impl(
            bob_did.clone(),
            0,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        assert!(preview_downgrade.can_read_my_market_before);
        assert!(!preview_downgrade.can_read_my_market_after);
        assert!(preview_downgrade.can_read_my_wot_before);
        assert!(!preview_downgrade.can_read_my_wot_after);
        assert!(preview_downgrade.can_write_my_sync_before);
        assert!(!preview_downgrade.can_write_my_sync_after);
        assert!(preview_downgrade.can_send_me_post_before);
        assert!(!preview_downgrade.can_send_me_post_after);
    }

    fn setup_wot_flow_trust_graph(
        alice_state: &AppState,
        bob_state: &AppState,
        carol_state: &AppState,
        alice_did: &str,
        bob_did: &str,
        carol_did: &str,
        password: &str,
    ) {
        save_contact_for(
            alice_state,
            password,
            make_contact(bob_did.to_string(), "Bob", 2, vec![]),
        );
        save_contact_for(
            bob_state,
            password,
            make_contact(alice_did.to_string(), "Alice", 2, vec![]),
        );
        save_contact_for(
            bob_state,
            password,
            make_contact(carol_did.to_string(), "Carol", 2, vec![]),
        );
        save_contact_for(
            carol_state,
            password,
            make_contact(bob_did.to_string(), "Bob", 2, vec![]),
        );
        save_contact_for(
            carol_state,
            password,
            make_contact(alice_did.to_string(), "Alice", 1, vec![]),
        );

        let can_alice = canonicalize_did(alice_did).unwrap();
        let can_bob = canonicalize_did(bob_did).unwrap();
        let bob_sync_pkg = {
            let mut bob_s = bob_state.service.lock().unwrap();
            let mut bob_reg = bob_state
                .get_or_load_wot_register(&mut bob_s, Some(password))
                .unwrap();
            bob_state
                .ensure_wot_list_signed(&mut bob_s, &mut bob_reg)
                .unwrap();
            bob_reg
                .prepare_sync_package(
                    Some(&can_alice),
                    None,
                    true,
                    humoco_wot::SyncScope::WithThirdParty,
                )
                .unwrap()
                .0
        };
        let mut alice_s = alice_state.service.lock().unwrap();
        let mut alice_reg = alice_state
            .get_or_load_wot_register(&mut alice_s, Some(password))
            .unwrap();
        let now = sync_client::current_unix_timestamp();
        let stats = alice_reg
            .import_sync_package(&bob_sync_pkg, Some(&can_bob), now)
            .unwrap();
        assert!(stats.accepted_total() >= 1);
        alice_state
            .save_wot_register(&mut alice_s, &alice_reg, Some(password))
            .unwrap();
    }

    #[tokio::test]
    async fn test_wot_channel_sync_flow_and_idempotency() {
        let base_dir = TempDirGuard(temp_test_dir("wot_sync_flow"));
        let password = "TestPassword123!";
        let alice_state = create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));
        let bob_state = create_test_state(setup_test_app(
            &base_dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        ));
        let carol_state = create_test_state(setup_test_app(
            &base_dir.0.join("carol"),
            "Carol",
            CHARLIE_PHRASE,
            password,
        ));
        let david_state = create_test_state(setup_test_app(
            &base_dir.0.join("david"),
            "David",
            READER1_PHRASE,
            password,
        ));

        let alice_did = wallet_did(&alice_state);
        let bob_did = wallet_did(&bob_state);
        let carol_did = wallet_did(&carol_state);

        let policy_dto = Some(FrontendMemberPolicyDto {
            direct_min: 2,
            hop2_enabled: true,
            bridge_min: 2,
            hop2_min: 2,
        });
        let (_draft, server, finalize_status) =
            setup_finalized_server(&alice_state, password, policy_dto, Some(300), Some(256)).await;
        for st in [&alice_state, &bob_state, &carol_state] {
            select_sync_target(st, password, finalize_status.descriptor.clone(), None);
        }
        setup_wot_flow_trust_graph(
            &alice_state,
            &bob_state,
            &carol_state,
            &alice_did,
            &bob_did,
            &carol_did,
            password,
        );

        let can_alice = canonicalize_did(&alice_did).unwrap();
        {
            let mut alice_s = alice_state.service.lock().unwrap();
            let alice_reg = alice_state
                .get_or_load_wot_register(&mut alice_s, Some(password))
                .unwrap();
            let readers = alice_reg.authorized_drop_readers();
            assert!(readers
                .iter()
                .any(|(d, c)| d == &canonicalize_did(&bob_did).unwrap() && *c == 1));
            assert!(readers
                .iter()
                .any(|(d, c)| d == &canonicalize_did(&carol_did).unwrap() && *c == 2));
        }

        let alice_sync_res =
            sync_market_channels_impl(None, Some(true), Some(password.to_string()), &alice_state)
                .await
                .unwrap();
        assert!(alice_sync_res.uploaded_to >= 1 && alice_sync_res.errors.is_empty());

        let wot_slot_bytes = {
            let slots = server.slots.lock().unwrap();
            let wot_key = slots
                .keys()
                .find(|k| k.ends_with(".wot"))
                .expect("Wot slot must exist on server");
            slots.get(wot_key).unwrap().clone()
        };
        assert_eq!(&wot_slot_bytes[0..8], humoco_market::SLOT_MULTI_MAGIC);

        let bob_sync_res =
            sync_market_channels_impl(None, None, Some(password.to_string()), &bob_state)
                .await
                .unwrap();
        assert!(bob_sync_res.imported_wot_lists >= 1 && bob_sync_res.errors.is_empty());
        {
            let mut bob_s = bob_state.service.lock().unwrap();
            assert!(bob_state
                .get_or_load_wot_register(&mut bob_s, Some(password))
                .unwrap()
                .raw_list_store
                .contains_key(&can_alice));
        }
        assert_eq!(
            sync_market_channels_impl(None, None, Some(password.to_string()), &bob_state)
                .await
                .unwrap()
                .imported_wot_lists,
            0
        );

        let carol_sync_res =
            sync_market_channels_impl(None, None, Some(password.to_string()), &carol_state)
                .await
                .unwrap();
        assert!(carol_sync_res.imported_wot_lists >= 1 && carol_sync_res.errors.is_empty());
        {
            let mut carol_s = carol_state.service.lock().unwrap();
            assert!(carol_state
                .get_or_load_wot_register(&mut carol_s, Some(password))
                .unwrap()
                .raw_list_store
                .contains_key(&can_alice));
        }
        assert_eq!(
            sync_market_channels_impl(None, None, Some(password.to_string()), &carol_state)
                .await
                .unwrap()
                .imported_wot_lists,
            0
        );
        assert_eq!(
            sync_market_channels_impl(None, None, Some(password.to_string()), &alice_state)
                .await
                .unwrap()
                .uploaded_to,
            0
        );
        assert_eq!(
            sync_market_channels_impl(None, None, Some(password.to_string()), &bob_state)
                .await
                .unwrap()
                .imported_wot_lists,
            1
        );
        assert_eq!(
            sync_market_channels_impl(None, None, Some(password.to_string()), &bob_state)
                .await
                .unwrap()
                .imported_wot_lists,
            0
        );

        let david_s = david_state.service.lock().unwrap();
        let david_sk = david_s
            .with_wallet_and_identity(|_w, id| id.signing_key.clone())
            .unwrap();
        let david_x_sk = human_money_core::crypto::ed25519_sk_to_x25519_sk(&david_sk);
        assert_eq!(
            humoco_market::open_multi_class_slot_blob(&wot_slot_bytes, &david_x_sk).unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn test_push_channel_members_hash_check_and_trust_change() {
        let base_dir_guard = TempDirGuard(temp_test_dir("members_hash_check"));
        let base_dir = &base_dir_guard.0;
        let password = "TestPassword123!";

        let alice_service =
            setup_test_app(&base_dir.join("alice"), "Alice", ALICE_PHRASE, password);
        let bob_service = setup_test_app(&base_dir.join("bob"), "Bob", BOB_PHRASE, password);

        let alice_state = create_test_state(alice_service);
        let bob_state = create_test_state(bob_service);

        let bob_did = {
            let s = bob_state.service.lock().unwrap();
            s.with_wallet(|w| w.get_user_id().to_string()).unwrap()
        };

        // 1. Prepare drop setup and finalize
        let draft = prepare_sync_setup_impl(
            Some(FrontendMemberPolicyDto {
                direct_min: 2,
                hop2_enabled: true,
                bridge_min: 2,
                hop2_min: 2,
            }),
            Some(300),
            Some(256),
            None,
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();

        let server =
            MockSyncServer::start(draft.data_dir.clone(), draft.admin_pubkey.clone()).await;

        let finalize_status = finalize_sync_setup_impl(
            server.base_url.clone(),
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();

        assert_eq!(finalize_status.data_dir, draft.data_dir);

        // Finalize pushes the 5 channels (card, wot, post, backup, lock)
        let initial_puts = *server.put_members_count.lock().unwrap();
        assert_eq!(
            initial_puts, 5,
            "Initial finalize should push all 5 channels"
        );

        // 2. Call sync_channel_members_impl immediately without any changes
        let pushed_again = sync_channel_members_impl(Some(password), &alice_state)
            .await
            .unwrap();
        assert_eq!(
            pushed_again, 0,
            "No channels should be pushed when members hash has not changed"
        );
        assert_eq!(
            *server.put_members_count.lock().unwrap(),
            initial_puts,
            "Server should receive zero new PUT requests"
        );

        // 3. Add Bob as a trusted contact (Level 2)
        let bob_contact = FrontendContact {
            did: bob_did.clone(),
            profile: FrontendUserProfile {
                first_name: Some("Bob".to_string()),
                ..Default::default()
            },
            tags: vec![],
            added_at: "2026-01-01T00:00:00Z".into(),
            notes: None,
            trust_level: Some(2),
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![],
            cosigner_veto_pub: None,
        };

        {
            let mut service = alice_state.service.lock().unwrap();
            alice_state
                .save_contact(&mut service, bob_contact.clone(), Some(password))
                .unwrap();
        }

        // 4. Call sync_channel_members_impl after trust level update
        let pushed_after_add = sync_channel_members_impl(Some(password), &alice_state)
            .await
            .unwrap();
        assert!(
            pushed_after_add > 0,
            "Channels with modified members should be pushed"
        );
        let puts_after_add = *server.put_members_count.lock().unwrap();
        assert!(
            puts_after_add > initial_puts,
            "Server should have received new PUT requests"
        );

        // 5. Calling again immediately should skip
        let pushed_noop = sync_channel_members_impl(Some(password), &alice_state)
            .await
            .unwrap();
        assert_eq!(
            pushed_noop, 0,
            "Subsequent call without changes must be skipped"
        );
        assert_eq!(*server.put_members_count.lock().unwrap(), puts_after_add);

        // 6. Change Bob's trust level from 2 to 1 (below direct_min=2 for drop access)
        let mut bob_untrusted = bob_contact.clone();
        bob_untrusted.trust_level = Some(1);
        {
            let mut service = alice_state.service.lock().unwrap();
            alice_state
                .save_contact(&mut service, bob_untrusted, Some(password))
                .unwrap();
        }

        let pushed_after_downgrade = sync_channel_members_impl(Some(password), &alice_state)
            .await
            .unwrap();
        assert!(
            pushed_after_downgrade > 0,
            "Trust change must trigger channel member re-upload"
        );
        let puts_after_downgrade = *server.put_members_count.lock().unwrap();
        assert!(
            puts_after_downgrade > puts_after_add,
            "Server must receive updated members PUT"
        );
    }

    fn build_signed_test_card_envelope(
        seed_byte: u8,
        v: u64,
        valid_until: u64,
        item_count: usize,
        hops: u8,
    ) -> humoco_market::CardEnvelope {
        use ed25519_dalek::SigningKey;
        use rand::rngs::StdRng;
        use rand::{RngCore, SeedableRng};

        let sk = SigningKey::from_bytes(&[seed_byte; 32]);
        let did = human_money_core::crypto::create_user_id(&sk.verifying_key()).unwrap();
        let mut rng = StdRng::seed_from_u64((seed_byte as u64) * 1000 + v);
        let mut items = Vec::with_capacity(item_count + 1);
        items.push((
            humoco_market::CardItem::Name {
                first_name: Some(format!("Maker-{}", seed_byte)),
                last_name: Some(format!("V{}", v)),
            },
            3,
        ));
        for idx in 0..item_count {
            let mut entropy = [0u8; 24];
            rng.fill_bytes(&mut entropy);
            let title = format!("Craft-{}-{}", idx, hex::encode(&entropy[..6]));
            let desc = format!("Local work batch {}", hex::encode(&entropy[6..24]));
            items.push((
                humoco_market::CardItem::Skill(humoco_market::Skill {
                    title,
                    text: Some(desc),
                    pricing: Some("10 M/h".to_string()),
                    is_remote: idx % 2 == 0,
                }),
                3,
            ));
        }

        let card = humoco_market::sign_sd_card(
            humoco_market::CardPayloadInput {
                did,
                v,
                valid_until,
                max_hops: 3,
                ad_count: 0,
                allow_inquiries: true,
                drops: vec![],
                cosigner_veto_pub: None,
            },
            items,
            &sk,
        )
        .unwrap();
        let wire =
            humoco_market::render_wire(&card, hops, humoco_market::WireFilter::Full).unwrap();
        humoco_market::CardEnvelope {
            card_wire: wire,
            hops,
        }
    }

    #[tokio::test]
    async fn test_base_and_delta_card_bundle_and_compaction_on_new_reader() {
        let base_dir = TempDirGuard(temp_test_dir("base_delta_compaction"));
        let password = "TestPassword123!";
        let bob_state = create_test_state(setup_test_app(
            &base_dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        ));
        let r1_state = create_test_state(setup_test_app(
            &base_dir.0.join("r1"),
            "Reader1",
            READER1_PHRASE,
            password,
        ));
        let r2_state = create_test_state(setup_test_app(
            &base_dir.0.join("r2"),
            "Reader2",
            READER2_PHRASE,
            password,
        ));

        let r1_did = wallet_did(&r1_state);
        let r2_did = wallet_did(&r2_state);
        let (_draft, server, finalize_status) =
            setup_finalized_server(&bob_state, password, None, None, None).await;
        let selected = set_selected_upload_syncs_impl(
            vec![finalize_status.descriptor.clone()],
            Some(password.to_string()),
            &bob_state,
        )
        .await
        .unwrap();
        assert_eq!(selected.len(), 1);

        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .mutate_ui_preferences(&mut s, Some(password), |prefs| {
                    prefs.wot_share_via_sync = false;
                })
                .unwrap();
        }
        save_contact_for(
            &bob_state,
            password,
            make_contact(r1_did, "Reader1", 2, vec![]),
        );
        assert!(
            sync_channel_members_impl(Some(password), &bob_state)
                .await
                .unwrap()
                >= 1
        );

        let now_secs = sync_client::current_unix_timestamp();
        let valid_until = now_secs + 365 * 86_400;
        {
            let mut s = bob_state.service.lock().unwrap();
            let mut store = humoco_market::CardStore::default();
            for seed in 20u8..38u8 {
                let env = build_signed_test_card_envelope(seed, now_secs, valid_until, 5, 1);
                humoco_market::accept_envelope(&mut store, &env, now_secs, 2000, None, &|_| false);
            }
            s.save_blob(
                crate::state::StorageTier::Cache,
                crate::state::STORE_MARKET_CARDS.key,
                &serde_json::to_vec(&store).unwrap(),
                Some(password),
            )
            .unwrap();
        }

        let first_up =
            sync_market_channels_impl(None, Some(true), Some(password.to_string()), &bob_state)
                .await
                .unwrap();
        assert_eq!(first_up.uploaded_to, 2);
        let keys_after_base: Vec<String> = server
            .slots
            .lock()
            .unwrap()
            .keys()
            .filter(|k| k.ends_with(".card"))
            .cloned()
            .collect();
        assert_eq!(keys_after_base.len(), 1);
        let base_key = keys_after_base[0].clone();
        assert!(!base_key.contains("delta"));
        let base_bytes_before = server.slots.lock().unwrap().get(&base_key).unwrap().clone();
        assert!(base_bytes_before.len() > 4096);

        let updated_v = now_secs + 120;
        let updated_env = build_signed_test_card_envelope(20, updated_v, valid_until, 0, 1);
        let updated_did = humoco_market::verify_sd_card(&updated_env.card_wire)
            .unwrap()
            .payload
            .did;
        {
            let mut store = load_card_store(&bob_state, password);
            humoco_market::accept_envelope(
                &mut store,
                &updated_env,
                updated_v,
                2000,
                None,
                &|_| false,
            );
            let mut s = bob_state.service.lock().unwrap();
            s.save_blob(
                crate::state::StorageTier::Cache,
                crate::state::STORE_MARKET_CARDS.key,
                &serde_json::to_vec(&store).unwrap(),
                Some(password),
            )
            .unwrap();
        }

        let delta_up =
            sync_market_channels_impl(None, None, Some(password.to_string()), &bob_state)
                .await
                .unwrap();
        assert_eq!(delta_up.uploaded_to, 1);
        let keys_after_delta: Vec<String> = server
            .slots
            .lock()
            .unwrap()
            .keys()
            .filter(|k| k.ends_with(".card") || k.ends_with(".card_delta"))
            .cloned()
            .collect();
        assert_eq!(keys_after_delta.len(), 2);
        assert!(keys_after_delta.iter().any(|k| k.ends_with(".card_delta")));
        assert_eq!(
            server
                .slots
                .lock()
                .unwrap()
                .get(&base_key)
                .unwrap()
                .as_slice(),
            base_bytes_before.as_slice()
        );

        select_sync_target(
            &r1_state,
            password,
            finalize_status.descriptor.clone(),
            None,
        );
        let r1_res = sync_market_channels_impl(None, None, Some(password.to_string()), &r1_state)
            .await
            .unwrap();
        assert_eq!(r1_res.decrypted_slots, 2);
        assert_eq!(r1_res.imported_cards, 19);
        let r1_store = load_card_store(&r1_state, password);
        assert_eq!(r1_store.cards.len(), 18);
        assert_eq!(
            r1_store
                .cards
                .values()
                .find(|c| c.card.payload.did == updated_did)
                .unwrap()
                .card
                .payload
                .v,
            updated_v
        );

        let r1_cooldown = sync_market_channels_with_options(
            None,
            None,
            Some(true),
            Some(password.to_string()),
            &r1_state,
        )
        .await
        .unwrap();
        assert_eq!(r1_cooldown.polled_syncs, 0);

        save_contact_for(
            &bob_state,
            password,
            make_contact(r2_did, "Reader2", 2, vec![]),
        );
        assert!(
            sync_channel_members_impl(Some(password), &bob_state)
                .await
                .unwrap()
                >= 1
        );
        let compact_up =
            sync_market_channels_impl(None, Some(true), Some(password.to_string()), &bob_state)
                .await
                .unwrap();
        assert_eq!(compact_up.uploaded_to, 2);
        let keys_after_compact: Vec<String> = server
            .slots
            .lock()
            .unwrap()
            .keys()
            .filter(|k| k.ends_with(".card") || k.ends_with(".card_delta"))
            .cloned()
            .collect();
        assert_eq!(keys_after_compact.len(), 1);
        assert!(keys_after_compact[0].ends_with(".card"));

        select_sync_target(&r2_state, password, finalize_status.descriptor, None);
        let r2_res = sync_market_channels_impl(None, None, Some(password.to_string()), &r2_state)
            .await
            .unwrap();
        assert_eq!(r2_res.decrypted_slots, 1);
        assert_eq!(r2_res.imported_cards, 18);
        let r2_store = load_card_store(&r2_state, password);
        assert_eq!(
            r2_store
                .cards
                .values()
                .find(|c| c.card.payload.did == updated_did)
                .unwrap()
                .card
                .payload
                .v,
            updated_v
        );
    }

    #[tokio::test]
    async fn test_quiet_friend_without_own_card_forwards_stored_cards() {
        let base_dir_guard = TempDirGuard(temp_test_dir("quiet_friend_forward"));
        let base_dir = &base_dir_guard.0;
        let password = "TestPassword123!";

        let alice_service =
            setup_test_app(&base_dir.join("alice"), "Alice", ALICE_PHRASE, password);
        let bob_service = setup_test_app(&base_dir.join("bob"), "Bob", BOB_PHRASE, password);

        let alice_state = create_test_state(alice_service);
        let bob_state = create_test_state(bob_service);

        let bob_did = bob_state
            .service
            .lock()
            .unwrap()
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let draft = prepare_sync_setup_impl(
            None,
            None,
            None,
            None,
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        let server =
            MockSyncServer::start(draft.data_dir.clone(), draft.admin_pubkey.clone()).await;
        let finalize_status = finalize_sync_setup_impl(
            server.base_url.clone(),
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();

        set_selected_upload_syncs_impl(
            vec![finalize_status.descriptor.clone()],
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();

        // Alice trusts Bob (Level 2), has NO published own market profile, and holds Carol's stored card
        let now_secs = sync_client::current_unix_timestamp();
        let third_party_env =
            build_signed_test_card_envelope(77, now_secs, now_secs + 365 * 86_400, 1, 1);
        let third_party_did = humoco_market::verify_sd_card(&third_party_env.card_wire)
            .unwrap()
            .payload
            .did;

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
                        added_at: "2026-01-01T00:00:00Z".into(),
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

            let mut store = humoco_market::CardStore::default();
            humoco_market::accept_envelope(
                &mut store,
                &third_party_env,
                now_secs,
                2000,
                None,
                &|_| false,
            );
            let bytes = serde_json::to_vec(&store).unwrap();
            s.save_blob(
                crate::state::StorageTier::Cache,
                crate::state::STORE_MARKET_CARDS.key,
                &bytes,
                Some(password),
            )
            .unwrap();
        }
        sync_channel_members_impl(Some(password), &alice_state)
            .await
            .unwrap();

        // Quiet Alice uploads stored third-party card even without own card
        let alice_sync =
            sync_market_channels_impl(None, Some(true), Some(password.to_string()), &alice_state)
                .await
                .unwrap();
        assert!(
            alice_sync.uploaded_to >= 1,
            "Quiet friend must still upload forwarded card bundle"
        );

        // Bob syncs and receives the forwarded card with hops == 2
        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .mutate_security_policy(&mut s, Some(password), |policy| {
                    policy.market_selected_syncs = vec![finalize_status.descriptor.clone()];
                })
                .unwrap();
        }
        let bob_sync =
            sync_market_channels_impl(None, None, Some(password.to_string()), &bob_state)
                .await
                .unwrap();
        assert!(
            bob_sync.imported_cards >= 1,
            "Newcomer Bob must receive forwarded card from quiet friend"
        );
        {
            let mut s = bob_state.service.lock().unwrap();
            let raw = s
                .load_blob(
                    crate::state::StorageTier::Cache,
                    crate::state::STORE_MARKET_CARDS.key,
                    Some(password),
                )
                .unwrap();
            let bob_store: humoco_market::CardStore = serde_json::from_slice(&raw).unwrap();
            let imported = bob_store
                .cards
                .values()
                .find(|c| c.card.payload.did == third_party_did)
                .expect("Forwarded card must be in Bob's CardStore");
            assert_eq!(imported.hops, 2);
        }
    }

    #[tokio::test]
    async fn test_muted_person_card_is_not_forwarded_while_non_muted_is_forwarded() {
        let base_dir_guard = TempDirGuard(temp_test_dir("muted_non_forward"));
        let base_dir = &base_dir_guard.0;
        let password = "TestPassword123!";

        let alice_service =
            setup_test_app(&base_dir.join("alice"), "Alice", ALICE_PHRASE, password);
        let bob_service = setup_test_app(&base_dir.join("bob"), "Bob", BOB_PHRASE, password);

        let alice_state = create_test_state(alice_service);
        let bob_state = create_test_state(bob_service);

        let bob_did = bob_state
            .service
            .lock()
            .unwrap()
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let draft = prepare_sync_setup_impl(
            None,
            None,
            None,
            None,
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        let server =
            MockSyncServer::start(draft.data_dir.clone(), draft.admin_pubkey.clone()).await;
        let finalize_status = finalize_sync_setup_impl(
            server.base_url.clone(),
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();

        set_selected_upload_syncs_impl(
            vec![finalize_status.descriptor.clone()],
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();

        let now_secs = sync_client::current_unix_timestamp();
        let muted_env =
            build_signed_test_card_envelope(77, now_secs, now_secs + 365 * 86_400, 1, 1);
        let muted_did = humoco_market::verify_sd_card(&muted_env.card_wire)
            .unwrap()
            .payload
            .did;
        let allowed_env =
            build_signed_test_card_envelope(78, now_secs, now_secs + 365 * 86_400, 1, 1);
        let allowed_did = humoco_market::verify_sd_card(&allowed_env.card_wire)
            .unwrap()
            .payload
            .did;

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
                        added_at: "2026-01-01T00:00:00Z".into(),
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

            let mut store = humoco_market::CardStore::default();
            for env in [&muted_env, &allowed_env] {
                humoco_market::accept_envelope(&mut store, env, now_secs, 2000, None, &|_| false);
            }
            let bytes = serde_json::to_vec(&store).unwrap();
            s.save_blob(
                crate::state::StorageTier::Cache,
                crate::state::STORE_MARKET_CARDS.key,
                &bytes,
                Some(password),
            )
            .unwrap();
        }

        crate::services::settings_service::patch_ui_preferences_impl(
            crate::settings::UiPreferencesPatch {
                muted_market_dids: Some(vec![muted_did.clone()]),
                ..Default::default()
            },
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();

        sync_channel_members_impl(Some(password), &alice_state)
            .await
            .unwrap();

        let alice_sync =
            sync_market_channels_impl(None, Some(true), Some(password.to_string()), &alice_state)
                .await
                .unwrap();
        assert!(alice_sync.uploaded_to >= 1);

        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .mutate_security_policy(&mut s, Some(password), |policy| {
                    policy.market_selected_syncs = vec![finalize_status.descriptor.clone()];
                })
                .unwrap();
        }
        let bob_sync =
            sync_market_channels_impl(None, None, Some(password.to_string()), &bob_state)
                .await
                .unwrap();
        assert_eq!(bob_sync.imported_cards, 1);

        let bob_store: humoco_market::CardStore = {
            let mut s = bob_state.service.lock().unwrap();
            let raw = s
                .load_blob(
                    crate::state::StorageTier::Cache,
                    crate::state::STORE_MARKET_CARDS.key,
                    Some(password),
                )
                .unwrap();
            serde_json::from_slice(&raw).unwrap()
        };
        assert!(
            bob_store
                .cards
                .values()
                .any(|c| c.card.payload.did == allowed_did),
            "Non-muted peer card must still be forwarded"
        );
        assert!(
            !bob_store
                .cards
                .values()
                .any(|c| c.card.payload.did == muted_did),
            "Muted person card must NOT be forwarded"
        );
    }

    #[tokio::test]
    async fn test_sync_admin_status_requires_finalized_live_server() {
        let base_dir_guard = TempDirGuard(temp_test_dir("admin_status_finalized"));
        let base_dir = &base_dir_guard.0;
        let password = "pw";
        let alice_service =
            setup_test_app(&base_dir.join("alice"), "Alice", ALICE_PHRASE, password);
        let state = create_test_state(alice_service);

        // Before any setup, admin status is None
        assert!(
            get_sync_admin_status_impl(Some(password.to_string()), &state)
                .await
                .unwrap()
                .is_none()
        );

        // Preparing setup (copying config.toml / generating ZIP) must NOT mark service as active
        let draft = prepare_sync_setup_impl(
            None,
            None,
            None,
            None,
            None,
            Some(password.to_string()),
            &state,
        )
        .unwrap();
        let toml_cfg = get_rust_sync_config_impl(Some(password.to_string()), &state).unwrap();
        assert!(toml_cfg.contains(&draft.admin_pubkey));
        assert!(toml_cfg.contains(&draft.data_dir));
        let zip_bytes = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            &draft.zip_base64,
        )
        .expect("prepare_sync_setup_impl must produce valid base64 ZIP bytes");
        assert!(
            zip_bytes.starts_with(b"PK\x03\x04"),
            "decoded setup artifact must be a PKZIP archive"
        );
        assert!(
            get_sync_admin_status_impl(Some(password.to_string()), &state)
                .await
                .unwrap()
                .is_none(),
            "Prepared draft with empty write_url must still return None"
        );

        // Finalizing against an unreachable server must fail and keep status as None
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = listener.local_addr().unwrap().port();
        drop(listener);
        let dead_url = format!("http://127.0.0.1:{}/sync.php", closed_port);

        let err = finalize_sync_setup_impl(dead_url, None, Some(password.to_string()), &state)
            .await
            .expect_err("Finalizing against unreachable server must fail");
        assert!(
            !err.message.is_empty(),
            "Unreachable server must return a clear error"
        );
        assert!(
            get_sync_admin_status_impl(Some(password.to_string()), &state)
                .await
                .unwrap()
                .is_none(),
            "Failed finalize must not persist active admin status"
        );

        // Finalizing against a live, valid server succeeds and activates admin status
        let server =
            MockSyncServer::start(draft.data_dir.clone(), draft.admin_pubkey.clone()).await;
        let finalized = finalize_sync_setup_impl(
            server.base_url.clone(),
            None,
            Some(password.to_string()),
            &state,
        )
        .await
        .unwrap();
        let expected_write_url = format!("{}/sync.php", server.base_url);
        assert_eq!(finalized.descriptor.write_url, expected_write_url);

        let status = get_sync_admin_status_impl(Some(password.to_string()), &state)
            .await
            .unwrap()
            .expect("Finalized service must return Some(FrontendSyncAdminStatus)");
        assert_eq!(status.descriptor.write_url, expected_write_url);
    }

    #[tokio::test]
    async fn test_probe_distinguishes_reachable_head_error_from_offline_and_validates_admin_read_url(
    ) {
        let base_dir_guard = TempDirGuard(temp_test_dir("probe_head_error_vs_offline"));
        let base_dir = &base_dir_guard.0;
        let password = "pw";

        // Custom mini HTTP server where ?info returns 200 OK, PUT ?members returns 204,
        // HEAD returns 405 Method Not Allowed, and ?info read_url points to non-loopback HTTP (invalid).
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_url = format!("http://127.0.0.1:{}/sync.php", port);

        let alice_service =
            setup_test_app(&base_dir.join("alice"), "Alice", ALICE_PHRASE, password);
        let alice_state = create_test_state(alice_service);
        let draft = prepare_sync_setup_impl(
            None,
            None,
            None,
            None,
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        let admin_pub = draft.admin_pubkey.clone();
        let valid_local_read = format!("http://127.0.0.1:{}/{}", port, draft.data_dir);

        let override_bad_read_url = std::sync::Arc::new(std::sync::Mutex::new(true));
        let bad_flag = std::sync::Arc::clone(&override_bad_read_url);
        let admin_pub_srv = admin_pub.clone();
        let valid_read_srv = valid_local_read.clone();

        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            while let Ok((mut stream, _)) = listener.accept().await {
                let bad_read = *bad_flag.lock().unwrap();
                let ap = admin_pub_srv.clone();
                let vr = valid_read_srv.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16_384];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");

                    let resp = if method == "GET" && path.contains("info") {
                        let read_u = if bad_read {
                            "http://misconfigured.example.org/d-bad".to_string()
                        } else {
                            vr
                        };
                        let body = serde_json::json!({
                            "drop_pub": ap,
                            "read_url": read_u,
                            "register_url": null,
                            "channels": ["card", "wot", "backup", "post"]
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else if method == "PUT" && path.contains("members") {
                        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n".to_string()
                    } else if method == "HEAD" {
                        "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n".to_string()
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_string()
                    };
                    stream
                        .write_all(resp.as_bytes())
                        .await
                        .expect("mock HTTP write must succeed");
                });
            }
        });

        // 1. Admin finalize & connection test MUST reject invalid info.read_url ("http://misconfigured.example.org/...")
        let conn_res =
            test_sync_connection_impl(server_url.clone(), Some(password.to_string()), &alice_state)
                .await
                .unwrap();
        assert!(!conn_res.success);
        assert!(conn_res.write_ok);
        assert!(!conn_res.read_ok);

        let fin_err = finalize_sync_setup_impl(
            server_url.clone(),
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .expect_err("finalize must reject invalid read_url reported by ?info");
        assert!(fin_err.message.contains("read_url"));

        // 2. Fix read_url on server; Bob probes while HEAD returns 405 Method Not Allowed.
        // Because ?info succeeds, Bob MUST get "pending_auth" (never "unreachable" / offline!).
        *override_bad_read_url.lock().unwrap() = false;

        let bob_service = setup_test_app(&base_dir.join("bob"), "Bob", BOB_PHRASE, password);
        let bob_state = create_test_state(bob_service);
        let alice_did = {
            let s = alice_state.service.lock().unwrap();
            s.with_wallet(|w| w.get_user_id().to_string()).unwrap()
        };

        // Also give Bob a healthy sync and set last_probed_at = Some(500) on an "unverified" contact sync
        // to prove recovered unverified endpoints are still probed when force=false.
        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .mutate_security_policy(&mut s, Some(password), |policy| {
                    policy.market_selected_syncs.push(FrontendSyncDescriptor {
                        write_url: "https://healthy.example.org/sync.php".to_string(),
                        read_url: "https://healthy.example.org/d-ok".to_string(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0x33),
                        status: "active".to_string(),
                        ..Default::default()
                    });
                })
                .unwrap();

            let contact = FrontendContact {
                did: alice_did,
                profile: FrontendUserProfile::default(),
                tags: vec![],
                added_at: chrono::Utc::now().to_rfc3339(),
                notes: None,
                trust_level: Some(2),
                desired_hops: Some(1),
                has_peer_list: false,
                peer_list_updated_at: None,
                syncs: vec![FrontendSyncDescriptor {
                    write_url: server_url.clone(),
                    read_url: String::new(),
                    drop_pub: String::new(),
                    status: "unverified".to_string(),
                    last_probed_at: Some(500),
                    ..Default::default()
                }],
                cosigner_veto_pub: None,
            };
            bob_state
                .save_contact(&mut s, contact, Some(password))
                .unwrap();
        }

        let probed = probe_contact_syncs_impl(false, Some(password.to_string()), &bob_state)
            .await
            .unwrap();
        assert_eq!(probed.len(), 1);
        assert_eq!(
            probed[0].status, "pending_auth",
            "Reachable server (?info 200) with failing HEAD (405) must report pending_auth, never unreachable"
        );
        assert_eq!(probed[0].fail_count, 0);
        assert_eq!(probed[0].read_url, valid_local_read);
        assert!(probed[0].last_seen_at.is_some());
    }

    #[tokio::test]
    async fn test_sync_admin_quotas_setup_status_and_remote_update() {
        let base_dir_guard = TempDirGuard(temp_test_dir("sync_admin_quotas"));
        let base_dir = &base_dir_guard.0;
        let password = "TestPassword123!";

        let alice_service =
            setup_test_app(&base_dir.join("alice"), "Alice", ALICE_PHRASE, password);
        let alice_state = create_test_state(alice_service);

        // 1. User quota < 10 MB must be rejected
        let too_small_err = prepare_sync_setup_impl(
            None,
            Some(300),
            Some(2048),
            Some(9),
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap_err();
        assert!(too_small_err.message.contains("10 MB"));

        // 2. Defaults match 2048 MB total / 300 members / 25 MB per user
        let draft = prepare_sync_setup_impl(
            None,
            None,
            None,
            None,
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        assert_eq!(draft.max_members, 300);
        assert_eq!(draft.max_total_storage_mb, 2048);
        assert_eq!(draft.max_user_storage_mb, 25);
        let toml = &draft.rust_config_toml;
        assert!(toml.contains("max_total_storage_mb = 2048"));
        assert!(toml.contains("max_admin_members = 300"));
        assert!(toml.contains("max_admin_user_storage_mb = 25"));

        let server =
            MockSyncServer::start(draft.data_dir.clone(), draft.admin_pubkey.clone()).await;
        let fin = finalize_sync_setup_impl(
            server.base_url.clone(),
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();
        assert_eq!(fin.max_members, 300);
        assert_eq!(fin.max_total_storage_mb, 2048);
        assert_eq!(fin.max_user_storage_mb, 25);

        // 3. Push live admin quota update via PUT ?admin_config
        let updated = update_sync_admin_config_impl(
            FrontendSyncAdminUpdateRequest {
                max_members: Some(450),
                max_total_storage_mb: Some(4096),
                max_user_storage_mb: Some(40),
                ..Default::default()
            },
            true,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();
        assert_eq!(updated.max_members, 450);
        assert_eq!(updated.max_total_storage_mb, 4096);
        assert_eq!(updated.max_user_storage_mb, 40);
        assert_eq!(*server.admin_config.lock().unwrap(), (4096, 450, 40));

        // 4. Subsequent GET ?status syncs live limits back into local state
        *server.admin_config.lock().unwrap() = (8192, 600, 50);
        let synced = get_sync_admin_status_impl(Some(password.to_string()), &alice_state)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(synced.max_total_storage_mb, 8192);
        assert_eq!(synced.max_members, 600);
        assert_eq!(synced.max_user_storage_mb, 50);
    }

    async fn setup_reach_shrink_network(
        base_dir: &std::path::Path,
        password: &str,
    ) -> (
        AppState,
        AppState,
        AppState,
        AppState,
        MockSyncServer,
        String,
        String,
    ) {
        use base64::Engine;

        let alice_state = create_test_state(setup_test_app(
            &base_dir.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));
        let eve_state = create_test_state(setup_test_app(
            &base_dir.join("eve"),
            "Eve",
            READER1_PHRASE,
            password,
        ));
        let bob_state = create_test_state(setup_test_app(
            &base_dir.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        ));
        let carol_state = create_test_state(setup_test_app(
            &base_dir.join("carol"),
            "Carol",
            CHARLIE_PHRASE,
            password,
        ));

        let alice_did = wallet_did(&alice_state);
        let eve_did = wallet_did(&eve_state);
        let bob_did = wallet_did(&bob_state);
        let carol_did = wallet_did(&carol_state);
        let can_alice = canonicalize_did(&alice_did).unwrap();
        let can_bob = canonicalize_did(&bob_did).unwrap();

        let policy_dto = Some(FrontendMemberPolicyDto {
            direct_min: 1,
            hop2_enabled: true,
            bridge_min: 1,
            hop2_min: 1,
        });
        let (_draft, server, fin) =
            setup_finalized_server(&alice_state, password, policy_dto, Some(300), None).await;
        for st in [&alice_state, &eve_state, &bob_state, &carol_state] {
            select_sync_target(st, password, fin.descriptor.clone(), Some(true));
        }
        for st in [&alice_state, &bob_state, &carol_state] {
            apply_reach_preset_impl("far".to_string(), Some(password.to_string()), st).unwrap();
        }

        save_contact_for(
            &bob_state,
            password,
            make_contact(carol_did, "Carol", 2, vec![]),
        );
        save_contact_for(
            &carol_state,
            password,
            make_contact(bob_did.clone(), "Bob", 2, vec![]),
        );
        let bob_init_pkg = {
            let mut bs = bob_state.service.lock().unwrap();
            let mut reg = bob_state
                .get_or_load_wot_register(&mut bs, Some(password))
                .unwrap();
            bob_state.ensure_wot_list_signed(&mut bs, &mut reg).unwrap();
            reg.prepare_sync_package(
                Some(&can_alice),
                None,
                true,
                humoco_wot::SyncScope::WithThirdParty,
            )
            .unwrap()
            .0
        };
        let alice_init_pkg = {
            save_contact_for(
                &alice_state,
                password,
                make_contact(eve_did, "Eve", 1, vec![]),
            );
            let mut s = alice_state.service.lock().unwrap();
            let mut reg = alice_state
                .get_or_load_wot_register(&mut s, Some(password))
                .unwrap();
            reg.import_sync_package(
                &bob_init_pkg,
                Some(&can_bob),
                sync_client::current_unix_timestamp(),
            )
            .unwrap();
            alice_state
                .save_wot_register(&mut s, &reg, Some(password))
                .unwrap();
            drop(s);
            save_contact_for(
                &alice_state,
                password,
                make_contact(bob_did, "Bob", 2, vec![]),
            );
            let mut s = alice_state.service.lock().unwrap();
            let mut reg_after = alice_state
                .get_or_load_wot_register(&mut s, Some(password))
                .unwrap();
            alice_state
                .ensure_wot_list_signed(&mut s, &mut reg_after)
                .unwrap();
            alice_state
                .save_wot_register(&mut s, &reg_after, Some(password))
                .unwrap();
            reg_after
                .prepare_sync_package(
                    Some(&can_bob),
                    None,
                    true,
                    humoco_wot::SyncScope::WithThirdParty,
                )
                .unwrap()
                .0
        };
        save_contact_for(
            &eve_state,
            password,
            make_contact(alice_did.clone(), "Alice", 1, vec![]),
        );
        {
            let mut s = bob_state.service.lock().unwrap();
            let mut reg = bob_state
                .get_or_load_wot_register(&mut s, Some(password))
                .unwrap();
            reg.import_sync_package(
                &alice_init_pkg,
                Some(&can_alice),
                sync_client::current_unix_timestamp(),
            )
            .unwrap();
            bob_state
                .save_wot_register(&mut s, &reg, Some(password))
                .unwrap();
        }
        save_contact_for(
            &bob_state,
            password,
            make_contact(alice_did.clone(), "Alice", 2, vec![]),
        );

        save_my_market_profile_impl(
            FrontendSaveMyMarketProfileRequest {
                profile: FrontendUserProfile {
                    first_name: Some("Alice".into()),
                    ..Default::default()
                },
                visibility: CardFieldVisibility::default(),
                skills: vec![],
                max_hops: 3,
                validity_years: 1,
                allow_inquiries: true,
                published: Some(true),
            },
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        let mut webp_bytes = Vec::with_capacity(30);
        webp_bytes.extend_from_slice(b"RIFF");
        webp_bytes.extend_from_slice(&(22u32).to_le_bytes());
        webp_bytes.extend_from_slice(b"WEBP");
        webp_bytes.extend_from_slice(b"VP8 ");
        webp_bytes.extend_from_slice(&(10u32).to_le_bytes());
        webp_bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x9d, 0x01, 0x2a]);
        webp_bytes.extend_from_slice(&120u16.to_le_bytes());
        webp_bytes.extend_from_slice(&120u16.to_le_bytes());
        let webp_uri = format!(
            "data:image/webp;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&webp_bytes)
        );
        upsert_ad_impl(
            FrontendAdInput {
                id: None,
                kind: humoco_market::AdKind::Offer,
                category: Default::default(),
                title: "Wildflower Honey".to_string(),
                text: Some("Fresh harvest".to_string()),
                pricing: Some("5 M".to_string()),
                duration_days: 90,
                allow_inquiries: true,
                is_remote: false,
                image_webp_data_uri: Some(Some(webp_uri)),
                event_at: None,
                event_all_day: false,
                published: Some(true),
            },
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        save_my_market_profile_impl(
            FrontendSaveMyMarketProfileRequest {
                profile: FrontendUserProfile {
                    first_name: Some("Bob".into()),
                    ..Default::default()
                },
                visibility: CardFieldVisibility::default(),
                skills: vec![],
                max_hops: 3,
                validity_years: 1,
                allow_inquiries: true,
                published: Some(true),
            },
            Some(password.to_string()),
            &bob_state,
        )
        .unwrap();

        (
            alice_state,
            eve_state,
            bob_state,
            carol_state,
            server,
            alice_did,
            can_alice,
        )
    }

    #[tokio::test]
    async fn test_reach_shrink_unpublish_trust_withdrawal_and_media_gc() {
        let base_dir = TempDirGuard(temp_test_dir("reach_shrink_tombstone_flow"));
        let password = "TestPassword123!";
        let (alice_state, eve_state, bob_state, carol_state, server, alice_did, can_alice) =
            setup_reach_shrink_network(&base_dir.0, password).await;

        assert!(
            sync_market_ok(&alice_state, true, password)
                .await
                .uploaded_to
                >= 1
        );
        assert!(server
            .slots
            .lock()
            .unwrap()
            .keys()
            .any(|k| k.ends_with(".media")));
        let bob_r1 = sync_market_ok(&bob_state, false, password).await;
        assert!(bob_r1.imported_cards >= 1);
        assert!(sync_market_ok(&bob_state, true, password).await.uploaded_to >= 1);
        assert!(
            sync_market_ok(&alice_state, false, password)
                .await
                .imported_wot_lists
                >= 1
        );
        assert_eq!(
            sync_market_ok(&alice_state, false, password)
                .await
                .polled_syncs,
            1
        );
        let eve_r1 = sync_market_channels_impl(
            Some(true),
            Some(false),
            Some(password.to_string()),
            &eve_state,
        )
        .await
        .unwrap();
        assert_eq!(eve_r1.status, MarketSyncStatus::Completed);
        assert!(eve_r1.imported_cards >= 1);
        assert!(eve_r1.errors.iter().all(|e| e.contains("HTTP 403")));
        assert!(
            sync_market_ok(&carol_state, false, password)
                .await
                .imported_cards
                >= 1
        );

        let eve_view_far = get_market_view_impl(Some(password.to_string()), &eve_state).unwrap();
        assert!(eve_view_far.people.iter().any(|p| p.did == can_alice));
        assert!(eve_view_far
            .board
            .iter()
            .any(|b| b.ad.title == "Wildflower Honey"));
        assert!(get_market_view_impl(Some(password.to_string()), &bob_state)
            .unwrap()
            .people
            .iter()
            .any(|p| p.did == can_alice));
        assert!(
            get_market_view_impl(Some(password.to_string()), &carol_state)
                .unwrap()
                .people
                .iter()
                .any(|p| p.did == can_alice)
        );
        {
            let mut cs = carol_state.service.lock().unwrap();
            let carol_reg = carol_state
                .get_or_load_wot_register(&mut cs, Some(password))
                .unwrap();
            assert!(!carol_reg
                .raw_list_store
                .get(&can_alice)
                .unwrap()
                .disclosures
                .is_empty());
        }

        // (b) Alice lowers reach to "near" -> Level-1 Eve & Hop-2 Carol receive tombstones.
        apply_reach_preset_impl("near".to_string(), Some(password.to_string()), &alice_state)
            .unwrap();
        assert!(
            sync_market_ok(&alice_state, false, password)
                .await
                .uploaded_to
                >= 1
        );
        let eve_r2 = sync_market_channels_impl(
            Some(true),
            Some(false),
            Some(password.to_string()),
            &eve_state,
        )
        .await
        .unwrap();
        assert_eq!(eve_r2.status, MarketSyncStatus::Completed);
        assert_eq!(eve_r2.imported_cards, 0);
        assert!(eve_r2.applied_tombstones >= 1);
        assert!(eve_r2.errors.iter().all(|e| e.contains("HTTP 403")));
        let eve_view_near = get_market_view_impl(Some(password.to_string()), &eve_state).unwrap();
        assert!(!eve_view_near.people.iter().any(|p| p.did == can_alice));
        assert!(!eve_view_near.board.iter().any(|b| b.owner_did == can_alice));

        assert!(
            sync_market_ok(&bob_state, false, password)
                .await
                .imported_cards
                >= 1
        );
        assert!(sync_market_ok(&bob_state, true, password).await.uploaded_to >= 1);
        let carol_r2 = sync_market_ok(&carol_state, false, password).await;
        assert_eq!(carol_r2.imported_cards, 0);
        assert!(carol_r2.applied_tombstones >= 1);
        assert!(
            !get_market_view_impl(Some(password.to_string()), &carol_state)
                .unwrap()
                .people
                .iter()
                .any(|p| p.did == can_alice)
        );
        {
            let mut cs = carol_state.service.lock().unwrap();
            let carol_reg = carol_state
                .get_or_load_wot_register(&mut cs, Some(password))
                .unwrap();
            assert!(carol_reg
                .raw_list_store
                .get(&can_alice)
                .unwrap()
                .disclosures
                .is_empty());
        }

        // (c) Unpublish deletes orphaned .media slot & hides Alice at Bob.
        set_card_published_impl(false, Some(password.to_string()), &alice_state)
            .await
            .unwrap();
        assert!(
            sync_market_ok(&alice_state, false, password)
                .await
                .uploaded_to
                >= 1
        );
        assert!(!server
            .slots
            .lock()
            .unwrap()
            .keys()
            .any(|k| k.ends_with(".media")));
        let bob_unpub = sync_market_ok(&bob_state, false, password).await;
        assert_eq!(bob_unpub.imported_cards, 0);
        assert!(bob_unpub.applied_tombstones >= 1);
        assert!(
            !get_market_view_impl(Some(password.to_string()), &bob_state)
                .unwrap()
                .people
                .iter()
                .any(|p| p.did == can_alice)
        );

        // (d) Bob sets Alice trust=0 -> immediate local CardStore & raw_list_store prune.
        save_contact_for(
            &bob_state,
            password,
            make_contact(alice_did, "Alice", 0, vec![]),
        );
        let store = load_card_store(&bob_state, password);
        assert!(!store.cards.values().any(|sc| {
            canonicalize_did(&sc.card.payload.did).ok().as_deref() == Some(can_alice.as_str())
        }));
        let mut bs = bob_state.service.lock().unwrap();
        assert!(!bob_state
            .get_or_load_wot_register(&mut bs, Some(password))
            .unwrap()
            .raw_list_store
            .contains_key(&can_alice));
    }

    fn make_signed_card(
        did: &str,
        sk: &ed25519_dalek::SigningKey,
        v: u64,
        hops: u8,
    ) -> humoco_market::CardEnvelope {
        let valid_until = sync_client::current_unix_timestamp() + 86_400;
        let card = humoco_market::sign_sd_card(
            humoco_market::CardPayloadInput {
                did: did.to_string(),
                v,
                valid_until,
                max_hops: 3,
                ad_count: 0,
                allow_inquiries: true,
                drops: vec![],
                cosigner_veto_pub: None,
            },
            vec![(
                humoco_market::CardItem::Name {
                    first_name: Some(format!("Card-V{}", v)),
                    last_name: None,
                },
                3,
            )],
            sk,
        )
        .unwrap();
        let wire =
            humoco_market::render_wire(&card, hops, humoco_market::WireFilter::Full).unwrap();
        humoco_market::CardEnvelope {
            card_wire: wire,
            hops,
        }
    }

    fn seed_carol_card_slot(
        carol_did: &str,
        carol_sk: &ed25519_dalek::SigningKey,
        carol_vk: ed25519_dalek::VerifyingKey,
        reader_vk: ed25519_dalek::VerifyingKey,
        server: &MockSyncServer,
        drop_pub: &str,
    ) {
        let carol_env = make_signed_card(carol_did, carol_sk, 2, 1);
        let bundle = humoco_market::sign_card_bundle(vec![carol_env], carol_did, carol_sk).unwrap();
        let sealed =
            humoco_market::seal_slot_blob(&bundle, &[reader_vk, carol_vk], 512 * 1024).unwrap();
        let stealth_carol =
            humoco_market::derive_member_stealth_pubkey(carol_sk, drop_pub).unwrap();
        server.members.lock().unwrap().push(stealth_carol.clone());
        server
            .slots
            .lock()
            .unwrap()
            .insert(format!("{stealth_carol}.card"), sealed);
    }

    fn setup_k1_shared_two_profile_state(
        wallet_root: &std::path::Path,
        password: &str,
    ) -> (std::sync::Arc<AppState>, String, String) {
        let mut shared_svc = human_money_core::app_service::AppService::new(wallet_root).unwrap();
        for (name, phrase) in [("Alice", ALICE_PHRASE), ("Bob", BOB_PHRASE)] {
            shared_svc
                .create_profile(
                    name,
                    phrase,
                    None,
                    password,
                    human_money_core::MnemonicLanguage::English,
                    "device-k1-test".into(),
                    true,
                    human_money_core::ProfileCreationOrigin::Fresh,
                )
                .unwrap();
            shared_svc.logout();
        }
        let profiles = shared_svc.list_profiles().unwrap();
        let alice_folder = profiles
            .iter()
            .find(|p| p.profile_name == "Alice")
            .unwrap()
            .folder_name
            .clone();
        let bob_folder = profiles
            .iter()
            .find(|p| p.profile_name == "Bob")
            .unwrap()
            .folder_name
            .clone();
        (
            std::sync::Arc::new(AppState::new(shared_svc)),
            alice_folder,
            bob_folder,
        )
    }

    #[tokio::test]
    async fn test_k1_sync_aborts_on_logout_and_profile_switch_without_overwriting_profile_b() {
        use std::sync::Arc;

        let base_dir = TempDirGuard(temp_test_dir("k1_cross_profile_sync"));
        let password = "TestPassword123!";
        let (state, alice_folder, bob_folder) =
            setup_k1_shared_two_profile_state(&base_dir.0.join("wallet_root"), password);

        let carol_state = create_test_state(setup_test_app(
            &base_dir.0.join("carol"),
            "Carol",
            CHARLIE_PHRASE,
            password,
        ));
        let (carol_did, carol_sk, carol_vk) = {
            let s = carol_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| {
                (id.user_id.clone(), id.signing_key.clone(), id.public_key)
            })
            .unwrap()
        };
        let r1_svc = setup_test_app(&base_dir.0.join("r1"), "Reader1", READER1_PHRASE, password);
        let (r1_did, r1_sk) = r1_svc
            .with_wallet_and_identity(|_, id| (id.user_id.clone(), id.signing_key.clone()))
            .unwrap();
        let r1_env = make_signed_card(&r1_did, &r1_sk, 1, 1);

        let policy_dto = Some(FrontendMemberPolicyDto {
            direct_min: 1,
            hop2_enabled: false,
            bridge_min: 1,
            hop2_min: 1,
        });
        let (_draft, server, fin) =
            setup_finalized_server(&carol_state, password, policy_dto, Some(300), None).await;

        let (alice_did, alice_vk) = {
            let mut s = state.service.lock().unwrap();
            s.login(&alice_folder, password, false, "device-k1-test".into())
                .unwrap();
            state.initialize_profile_session(&mut s, password).unwrap();
            s.with_wallet_and_identity(|_, id| (id.user_id.clone(), id.public_key))
                .unwrap()
        };
        select_sync_target(&state, password, fin.descriptor.clone(), None);
        save_contact_for(
            &state,
            password,
            make_contact(carol_did.clone(), "Carol", 2, vec![fin.descriptor.clone()]),
        );

        crate::commands::auth::logout_impl(&state);
        {
            let mut s = state.service.lock().unwrap();
            s.login(&bob_folder, password, false, "device-k1-test".into())
                .unwrap();
            state.initialize_profile_session(&mut s, password).unwrap();
            let mut bob_store = humoco_market::CardStore::default();
            let out = humoco_market::accept_envelope(
                &mut bob_store,
                &r1_env,
                sync_client::current_unix_timestamp(),
                2000,
                None,
                &|_| false,
            );
            assert!(matches!(out, humoco_market::AcceptOutcome::Accepted { .. }));
            crate::state::save_store(
                &mut s,
                crate::state::STORE_MARKET_CARDS,
                &bob_store,
                Some(password),
            )
            .unwrap();
        }
        save_contact_for(
            &state,
            password,
            make_contact(r1_did.clone(), "BobOnly", 2, vec![]),
        );
        crate::commands::auth::logout_impl(&state);

        {
            let mut s = state.service.lock().unwrap();
            s.login(&alice_folder, password, false, "device-k1-test".into())
                .unwrap();
            state.initialize_profile_session(&mut s, password).unwrap();
        }
        save_contact_for(
            &carol_state,
            password,
            make_contact(alice_did, "Alice", 2, vec![]),
        );
        seed_carol_card_slot(
            &carol_did,
            &carol_sk,
            carol_vk,
            alice_vk,
            &server,
            &fin.descriptor.drop_pub,
        );

        let (hit_rx, release_tx) = server.arm_pause_gate("index.json");
        let state_bg = Arc::clone(&state);
        let sync_handle = tokio::spawn(async move {
            sync_market_channels_impl(
                Some(true),
                Some(false),
                Some(password.to_string()),
                &state_bg,
            )
            .await
        });

        hit_rx.await.unwrap();
        crate::commands::auth::logout_impl(&state);
        {
            let mut s = state.service.lock().unwrap();
            s.login(&bob_folder, password, false, "device-k1-test".into())
                .unwrap();
            state.initialize_profile_session(&mut s, password).unwrap();
        }
        release_tx
            .send(true)
            .expect("pause gate receiver must remain active");
        let res = sync_handle.await.unwrap().unwrap();
        assert_eq!(res.imported_cards, 0);

        let bob_store = load_card_store(&state, password);
        assert!(bob_store.cards.contains_key(&r1_did));
        assert!(!bob_store.cards.contains_key(&carol_did));
        let mut s = state.service.lock().unwrap();
        let bob_sync: StoredSyncState = crate::state::load_store_or_default(
            &mut s,
            crate::state::STORE_MARKET_SYNC,
            Some(password),
        )
        .unwrap();
        assert_eq!(bob_sync.last_poll_at, None);
        assert!(state
            .load_contacts(&mut s, Some(password))
            .unwrap()
            .iter()
            .any(|c| c.did == r1_did));
    }

    #[tokio::test]
    async fn test_k1_sync_aborts_on_same_profile_logout_and_relogin() {
        use std::sync::Arc;

        let base_dir = TempDirGuard(temp_test_dir("k1_same_profile_relogin"));
        let password = "TestPassword123!";
        let alice_svc = setup_test_app(&base_dir.0.join("alice"), "Alice", ALICE_PHRASE, password);
        let alice_folder = alice_svc.list_profiles().unwrap()[0].folder_name.clone();
        let state = Arc::new(AppState::new(alice_svc));
        let carol_state = create_test_state(setup_test_app(
            &base_dir.0.join("carol"),
            "Carol",
            CHARLIE_PHRASE,
            password,
        ));
        let (carol_did, carol_sk, carol_vk) = {
            let s = carol_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| {
                (id.user_id.clone(), id.signing_key.clone(), id.public_key)
            })
            .unwrap()
        };

        let (_draft, server, fin) =
            setup_finalized_server(&carol_state, password, None, Some(300), None).await;
        select_sync_target(&state, password, fin.descriptor.clone(), None);
        save_contact_for(
            &state,
            password,
            make_contact(carol_did.clone(), "Carol", 2, vec![fin.descriptor.clone()]),
        );
        let alice_vk = state
            .service
            .lock()
            .unwrap()
            .with_wallet_and_identity(|_, id| id.public_key)
            .unwrap();
        seed_carol_card_slot(
            &carol_did,
            &carol_sk,
            carol_vk,
            alice_vk,
            &server,
            &fin.descriptor.drop_pub,
        );

        let (hit_rx, release_tx) = server.arm_pause_gate("index.json");
        let state_bg = Arc::clone(&state);
        let sync_handle = tokio::spawn(async move {
            sync_market_channels_impl(
                Some(true),
                Some(false),
                Some(password.to_string()),
                &state_bg,
            )
            .await
        });

        hit_rx.await.unwrap();
        crate::commands::auth::logout_impl(&state);
        {
            let mut s = state.service.lock().unwrap();
            s.login(&alice_folder, password, false, "device-drops-test".into())
                .unwrap();
            state.initialize_profile_session(&mut s, password).unwrap();
        }
        release_tx
            .send(true)
            .expect("pause gate receiver must remain active");
        let res = sync_handle.await.unwrap().unwrap();
        assert_eq!(res.imported_cards, 0);

        let store = load_card_store(&state, password);
        assert!(!store.cards.contains_key(&carol_did));
        let mut s = state.service.lock().unwrap();
        let sync_st: StoredSyncState = crate::state::load_store_or_default(
            &mut s,
            crate::state::STORE_MARKET_SYNC,
            Some(password),
        )
        .unwrap();
        assert_eq!(sync_st.last_poll_at, None);
    }

    #[tokio::test]
    async fn test_h1_market_poll_preserves_concurrent_qr_import_and_deletion_tombstone() {
        use crate::services::market_service::{
            delete_foreign_contact_card_impl, import_contact_card_impl,
        };
        use crate::test_support::{temp_test_dir, BOB_PHRASE, CHARLIE_PHRASE, READER1_PHRASE};
        use std::sync::Arc;

        let base_dir = TempDirGuard(temp_test_dir("h1_market_poll_concurrency"));
        let password = "TestPassword123!";
        let bob_state = Arc::new(create_test_state(setup_test_app(
            &base_dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        )));
        let carol_state = create_test_state(setup_test_app(
            &base_dir.0.join("carol"),
            "Carol",
            CHARLIE_PHRASE,
            password,
        ));
        let dave_svc = setup_test_app(&base_dir.0.join("dave"), "Dave", READER1_PHRASE, password);

        let (carol_did, carol_sk, carol_vk) = {
            let s = carol_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| {
                (id.user_id.clone(), id.signing_key.clone(), id.public_key)
            })
            .unwrap()
        };
        let (dave_did, dave_sk) = dave_svc
            .with_wallet_and_identity(|_, id| (id.user_id.clone(), id.signing_key.clone()))
            .unwrap();

        let (_draft, server, fin) =
            setup_finalized_server(&carol_state, password, None, Some(300), None).await;
        select_sync_target(&bob_state, password, fin.descriptor.clone(), None);
        save_contact_for(
            &bob_state,
            password,
            make_contact(carol_did.clone(), "Carol", 2, vec![fin.descriptor.clone()]),
        );
        let bob_vk = {
            let mut s = bob_state.service.lock().unwrap();
            let mut initial_store = humoco_market::CardStore::default();
            let carol_env = make_signed_card(&carol_did, &carol_sk, 1, 1);
            let out = humoco_market::accept_envelope(
                &mut initial_store,
                &carol_env,
                sync_client::current_unix_timestamp(),
                2000,
                None,
                &|_| false,
            );
            assert!(matches!(out, humoco_market::AcceptOutcome::Accepted { .. }));
            crate::state::save_store(
                &mut s,
                crate::state::STORE_MARKET_CARDS,
                &initial_store,
                Some(password),
            )
            .unwrap();
            s.with_wallet_and_identity(|_, id| id.public_key).unwrap()
        };

        let carol_env_srv = make_signed_card(&carol_did, &carol_sk, 1, 1);
        let srv_bundle =
            humoco_market::sign_card_bundle(vec![carol_env_srv], &carol_did, &carol_sk).unwrap();
        let sealed =
            humoco_market::seal_slot_blob(&srv_bundle, &[bob_vk, carol_vk], 512 * 1024).unwrap();
        let stealth_carol =
            humoco_market::derive_member_stealth_pubkey(&carol_sk, &fin.descriptor.drop_pub)
                .unwrap();
        server.members.lock().unwrap().push(stealth_carol.clone());
        server
            .slots
            .lock()
            .unwrap()
            .insert(format!("{}.card", stealth_carol), sealed);

        let (hit_rx, release_tx) = server.arm_pause_gate("index.json");
        let bob_bg = Arc::clone(&bob_state);
        let poll_handle = tokio::spawn(async move {
            sync_market_channels_impl(Some(true), Some(false), Some(password.to_string()), &bob_bg)
                .await
        });

        hit_rx.await.unwrap();

        let dave_env = make_signed_card(&dave_did, &dave_sk, 1, 1);
        import_contact_card_impl(
            serde_json::to_string(&dave_env).unwrap(),
            Some(password.to_string()),
            &bob_state,
        )
        .unwrap();
        delete_foreign_contact_card_impl(carol_did.clone(), Some(password.to_string()), &bob_state)
            .unwrap();

        release_tx
            .send(true)
            .expect("pause gate receiver must remain active");
        let poll_res = poll_handle.await.unwrap().unwrap();
        assert_eq!(poll_res.status, MarketSyncStatus::Completed);
        assert_eq!(poll_res.imported_cards, 0);

        let final_store = load_card_store(&bob_state, password);
        assert!(final_store.cards.contains_key(&dave_did));
        assert!(!final_store.cards.contains_key(&carol_did));
        assert_eq!(final_store.deleted_card_versions.get(&carol_did), Some(&1));
    }

    #[tokio::test]
    async fn f4_sync_market_channels_reports_tagged_wifi_skip_status() {
        let dir = TempDirGuard(temp_test_dir("f4_market_sync_status"));
        let password = "pw-f4";
        let state = create_test_state(setup_test_app(
            &dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));
        {
            let mut s = state.service.lock().unwrap();
            let mut prefs = state
                .get_or_load_ui_preferences(&mut s, Some(password))
                .unwrap();
            prefs.market_poll_wifi_only = true;
            state
                .save_ui_preferences(&mut s, prefs, Some(password))
                .unwrap();
        }
        let res =
            sync_market_channels_impl(Some(false), Some(false), Some(password.to_string()), &state)
                .await
                .unwrap();
        assert_eq!(res.status, MarketSyncStatus::SkippedWifiOnly);
    }

    #[tokio::test]
    async fn s09_f1_probe_pin_mismatch_foreign_slot_and_public_sync_pin() {
        let dir = TempDirGuard(temp_test_dir("s09_f1_pins"));
        let pw = "StrongPassword123!";
        let alice_state = create_test_state(setup_test_app(
            &dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            pw,
        ));
        let bob_svc = setup_test_app(&dir.0.join("bob"), "Bob", BOB_PHRASE, pw);
        let (bob_did, bob_sk) = bob_svc
            .with_wallet_and_identity(|w, id| (w.get_user_id().to_string(), id.signing_key.clone()))
            .unwrap();

        let real_pub = hex::encode(
            ed25519_dalek::SigningKey::from_bytes(&[0x11u8; 32])
                .verifying_key()
                .as_bytes(),
        );
        let rogue_pub = hex::encode(
            ed25519_dalek::SigningKey::from_bytes(&[0x22u8; 32])
                .verifying_key()
                .as_bytes(),
        );

        // 1. Rogue server presenting wrong drop_pub must NOT overwrite pinned drop_pub/read_url or clear "revoked".
        let rogue_srv = MockSyncServer::start("d-rogue".to_string(), rogue_pub.clone()).await;
        let orig_read = "https://original.example.org/d-real".to_string();
        let bob_foreign_slot =
            humoco_market::derive_member_stealth_pubkey(&bob_sk, &real_pub).unwrap();
        let bob_contact = FrontendContact {
            did: bob_did.clone(),
            profile: FrontendUserProfile::default(),
            tags: vec![],
            added_at: "2026-01-01T00:00:00Z".to_string(),
            notes: None,
            trust_level: Some(2),
            desired_hops: Some(1),
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![FrontendSyncDescriptor {
                write_url: format!("{}/sync.php", rogue_srv.base_url),
                read_url: orig_read.clone(),
                slot_id: Some(bob_foreign_slot.clone()),
                drop_pub: real_pub.clone(),
                status: "revoked".to_string(),
                sunset_at: Some(12345),
                ..Default::default()
            }],
            cosigner_veto_pub: None,
        };
        {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .save_contact(&mut s, bob_contact, Some(pw))
                .unwrap();
        }
        let probed = probe_contact_syncs_impl(true, Some(pw.to_string()), &alice_state)
            .await
            .unwrap();
        assert_eq!(probed.len(), 1);
        assert_eq!(probed[0].drop_pub, real_pub);
        assert_eq!(probed[0].read_url, orig_read);
        assert_eq!(probed[0].status, "revoked");

        // 2. Real server where only Bob's foreign slot_id is authorized, NOT Alice:
        //    Alice must probe her OWN stealth key -> pending_auth, never active;
        //    once Alice is authorized, auto-activated market_selected_syncs[0].slot_id must be None.
        let good_srv = MockSyncServer::start("d-good".to_string(), real_pub.clone()).await;
        good_srv
            .members
            .lock()
            .unwrap()
            .push(bob_foreign_slot.clone());
        {
            let mut s = alice_state.service.lock().unwrap();
            let mut contacts = alice_state.load_contacts(&mut s, Some(pw)).unwrap();
            contacts[0].syncs = vec![FrontendSyncDescriptor {
                write_url: format!("{}/sync.php", good_srv.base_url),
                read_url: String::new(),
                slot_id: Some(bob_foreign_slot),
                drop_pub: real_pub.clone(),
                status: "unverified".to_string(),
                ..Default::default()
            }];
            alice_state
                .save_contact(&mut s, contacts.remove(0), Some(pw))
                .unwrap();
        }
        let p2 = probe_contact_syncs_impl(true, Some(pw.to_string()), &alice_state)
            .await
            .unwrap();
        assert_eq!(p2[0].status, "pending_auth");

        let alice_stealth = {
            let s = alice_state.service.lock().unwrap();
            let ask = s
                .with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap();
            humoco_market::derive_member_stealth_pubkey(&ask, &real_pub).unwrap()
        };
        good_srv.members.lock().unwrap().push(alice_stealth);
        let p3 = probe_contact_syncs_impl(true, Some(pw.to_string()), &alice_state)
            .await
            .unwrap();
        assert_eq!(p3[0].status, "active");
        {
            let mut s = alice_state.service.lock().unwrap();
            let pol = alice_state
                .get_or_load_security_policy(&mut s, Some(pw))
                .unwrap();
            assert_eq!(pol.market_selected_syncs.len(), 1);
            assert_eq!(pol.market_selected_syncs[0].slot_id, None);
        }

        // 3. save_public_sync_impl must fail closed on drop_pub key pin mismatch.
        let pub_w = format!("{}/sync.php", good_srv.base_url);
        let pub_r = format!("{}/d-good", good_srv.base_url);
        save_public_sync_impl(
            pub_w.clone(),
            pub_r.clone(),
            real_pub,
            None,
            true,
            Some(pw.to_string()),
            &alice_state,
        )
        .await
        .unwrap();
        let pin_err = save_public_sync_impl(
            pub_w,
            pub_r,
            rogue_pub,
            None,
            true,
            Some(pw.to_string()),
            &alice_state,
        )
        .await
        .unwrap_err();
        assert!(pin_err.message.contains("pin mismatch"));
    }

    #[tokio::test]
    async fn s09_f2_admin_verify_drop_pub_before_push_and_reject_zero_revocation() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = TempDirGuard(temp_test_dir("s09_f2_admin_checks"));
        let pw = "StrongPassword123!";
        let state = create_test_state(setup_test_app(&dir.0, "Alice", ALICE_PHRASE, pw));
        let draft =
            prepare_sync_setup_impl(None, None, None, None, None, Some(pw.to_string()), &state)
                .unwrap();
        assert_eq!(draft.admin_pubkey.len(), 64);

        let rev_err =
            revoke_own_sync_server_impl(Some(0), None, None, Some(pw.to_string()), &state)
                .await
                .unwrap_err();
        assert!(rev_err.message.contains("greater than 0"));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let push_hits = Arc::new(AtomicUsize::new(0));
        let push_hits_srv = Arc::clone(&push_hits);
        let wrong_pub = hex::encode(
            ed25519_dalek::SigningKey::from_bytes(&[0x77u8; 32])
                .verifying_key()
                .as_bytes(),
        );
        let read_url = format!("http://127.0.0.1:{}/d-wrong", port);

        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("members") {
                    push_hits_srv.fetch_add(1, Ordering::SeqCst);
                }
                let body = serde_json::json!({
                    "drop_pub": wrong_pub,
                    "read_url": read_url,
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

        let url = format!("http://127.0.0.1:{}/sync.php", port);
        let test_res = test_sync_connection_impl(url.clone(), Some(pw.to_string()), &state)
            .await
            .unwrap();
        assert!(!test_res.success);
        assert!(!test_res.write_ok);
        assert_eq!(
            push_hits.load(Ordering::SeqCst),
            0,
            "S09-F2: must never push signed members to a server whose ?info drop_pub mismatches"
        );

        let fin_err = finalize_sync_setup_impl(url, None, Some(pw.to_string()), &state)
            .await
            .unwrap_err();
        assert!(fin_err.message.contains("mismatch"));

        srv.await.expect("mock server task must exit cleanly");
    }

    #[tokio::test]
    async fn s09_f6_f8_known_offender_timeout_zero_and_stale_cache() {
        use human_money_core::models::conflict::{
            ConflictRole, ProofOfDoubleSpend, ProofStoreEntry,
        };

        let dir = TempDirGuard(temp_test_dir("s09_f6_f8_offender_t0"));
        let pw = "StrongPassword123!";
        let wallet_dir = dir.0.join("alice");
        let alice_state = create_test_state(setup_test_app(&wallet_dir, "Alice", ALICE_PHRASE, pw));
        let bob_did = setup_test_app(&dir.0.join("bob"), "Bob", BOB_PHRASE, pw)
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let alice_did = alice_state
            .service
            .lock()
            .unwrap()
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        {
            let mut s = alice_state.service.lock().unwrap();
            let can_bob = crate::state::canonicalize_did(&bob_did).unwrap();
            let mut reg = alice_state
                .get_or_load_wot_register(&mut s, Some(pw))
                .unwrap();
            reg.own_contacts.insert(
                can_bob,
                humoco_wot::OwnTrustEntry {
                    level: 3,
                    desired_hops: 1,
                    updated_at: 100,
                },
            );
            alice_state
                .save_wot_register(&mut s, &reg, Some(pw))
                .unwrap();

            let (wallet, _) = s.get_unlocked_mut_for_test();
            wallet.proof_store.proofs.insert(
                "proof-s09-offender".to_string(),
                ProofStoreEntry {
                    proof: ProofOfDoubleSpend {
                        proof_id: "proof-s09-offender".to_string(),
                        offender_id: bob_did.clone(),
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
                    origin: Default::default(),
                },
            );
            s.set_conflict_local_override("proof-s09-offender", false, None, Some(pw))
                .unwrap();

            alice_state
                .mutate_security_policy(&mut s, Some(pw), |p| {
                    p.session_timeout_seconds = 0;
                    p.public_syncs.push(crate::settings::StoredPublicSync {
                        write_url: "https://revoked-pub.example/sync.php".into(),
                        read_url: "https://revoked-pub.example/d".into(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0x11),
                        access_pubkey: crate::test_support::test_ed25519_pub_hex(0x22),
                        enabled: true,
                        authorized_channels: vec!["card".into()],
                        status: "revoked".into(),
                        ..Default::default()
                    });
                })
                .unwrap();
        }

        let impact = preview_contact_trust_change_impl(
            bob_did.clone(),
            3,
            Some(pw.to_string()),
            &alice_state,
        )
        .unwrap();
        assert!(!impact.can_read_my_market_before);
        assert!(!impact.can_read_my_market_after);
        assert!(!impact.can_write_my_sync_before);
        assert!(!impact.can_write_my_sync_after);

        // Reload wallet under timeout == 0 (!is_session_active()) and exercise Unlocked readers without password.
        let mut reloaded_svc = human_money_core::app_service::AppService::new(&wallet_dir).unwrap();
        let folder = reloaded_svc.list_profiles().unwrap()[0].folder_name.clone();
        reloaded_svc
            .login(&folder, pw, false, "device-drops-test".to_string())
            .unwrap();
        let reloaded_state =
            create_test_state(human_money_core::app_service::AppService::new(&wallet_dir).unwrap());
        reloaded_state
            .initialize_profile_session(&mut reloaded_svc, pw)
            .unwrap();
        *reloaded_state.service.lock().unwrap() = reloaded_svc;
        assert!(!reloaded_state.service.lock().unwrap().is_session_active());

        let overview = get_sync_overview_status_impl(None, &reloaded_state).unwrap();
        assert_eq!(overview.public_syncs, 0);
        let discovered = discover_available_syncs_impl(None, &reloaded_state)
            .await
            .unwrap();
        assert!(discovered.is_empty());
        assert!(get_sync_admin_status_impl(None, &reloaded_state)
            .await
            .unwrap()
            .is_none());
        let impact_t0 =
            preview_contact_trust_change_impl(bob_did, 3, None, &reloaded_state).unwrap();
        assert!(!impact_t0.can_read_my_market_after);

        // Advance generation while leaving cached slot intact to prove get_cached_store rejects stale generation.
        assert!(reloaded_state.get_cached_security_policy().is_ok());
        reloaded_state
            .session_generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let stale_err = reloaded_state
            .get_cached_security_policy()
            .expect_err("stale session_generation must reject cached SecurityPolicy");
        assert!(
            stale_err.to_string().contains("SecurityPolicy not loaded"),
            "unexpected error: {stale_err}"
        );
    }

    #[test]
    fn s02_x1_sync_bundle_import_clamps_forwarded_hops_and_rejects_tampered_writers() {
        let base_dir = TempDirGuard(temp_test_dir("s02_x1_writer_binding"));
        let password = "TestPassword123!";
        let alice_svc = setup_test_app(&base_dir.0.join("alice"), "Alice", ALICE_PHRASE, password);
        let bob_svc = setup_test_app(&base_dir.0.join("bob"), "Bob", BOB_PHRASE, password);
        let carol_svc =
            setup_test_app(&base_dir.0.join("carol"), "Carol", CHARLIE_PHRASE, password);

        let (alice_did, alice_sk, alice_vk) = alice_svc
            .with_wallet_and_identity(|_, id| {
                (id.user_id.clone(), id.signing_key.clone(), id.public_key)
            })
            .unwrap();
        let (bob_did, bob_sk) = bob_svc
            .with_wallet_and_identity(|_, id| (id.user_id.clone(), id.signing_key.clone()))
            .unwrap();
        let (carol_did, carol_sk) = carol_svc
            .with_wallet_and_identity(|_, id| (id.user_id.clone(), id.signing_key.clone()))
            .unwrap();
        let alice_x_sk = human_money_core::services::crypto::dh::ed25519_sk_to_x25519_sk(&alice_sk);

        let now = sync_client::current_unix_timestamp();

        // 1. Bob forwards Carol's card (max_hops=3) claiming hops=1 inside Bob's signed CardBundle.
        //    open_slot_blob verifies Bob's writer attestation, and import_decrypted_card_bundle
        //    passes Some(bob_did) into accept_envelope_with_writer -> clamped to effective_hops = 2.
        let carol_env_hop3 = make_signed_card(&carol_did, &carol_sk, 1, 1);
        let forwarded_bundle =
            humoco_market::sign_card_bundle(vec![carol_env_hop3.clone()], &bob_did, &bob_sk)
                .unwrap();
        let sealed_forwarded =
            humoco_market::seal_slot_blob(&forwarded_bundle, &[alice_vk], 512 * 1024).unwrap();
        let opened_forwarded = humoco_market::open_slot_blob(&sealed_forwarded, &alice_x_sk)
            .unwrap()
            .expect("Alice must decrypt Bob's valid signed SlotBlob");
        assert_eq!(opened_forwarded.writer_did, bob_did);

        let mut store = humoco_market::CardStore::default();
        let mut sync_state = StoredSyncState::default();
        let mut address_book = crate::models::FrontendAddressBook::default();
        let mut contacts_changed = false;
        let (accepted_cnt, _, _) = super::card_sync::import_decrypted_card_bundle(
            opened_forwarded,
            "https://bob.example/d",
            now,
            100,
            &alice_svc,
            &mut store,
            &mut sync_state,
            &mut address_book,
            &mut contacts_changed,
        );
        assert_eq!(accepted_cnt, 1);
        assert_eq!(
            store.cards.get(&carol_did).map(|s| s.hops),
            Some(2),
            "Forwarded third-party card claiming hops=1 inside Bob's CardBundle must clamp to 2"
        );

        // 2. Carol's card with max_hops=1 forwarded by Bob claiming hops=1 MUST be rejected when clamped to 2.
        let carol_hop1_card = humoco_market::sign_sd_card(
            humoco_market::CardPayloadInput {
                did: carol_did.clone(),
                v: 2,
                valid_until: now + 86_400,
                max_hops: 1,
                ad_count: 0,
                allow_inquiries: false,
                drops: vec![],
                cosigner_veto_pub: None,
            },
            vec![(
                humoco_market::CardItem::Name {
                    first_name: Some("CarolDirectOnly".to_string()),
                    last_name: None,
                },
                1,
            )],
            &carol_sk,
        )
        .unwrap();
        let carol_hop1_env = humoco_market::CardEnvelope {
            hops: 1,
            card_wire: humoco_market::render_wire(
                &carol_hop1_card,
                1,
                humoco_market::WireFilter::Full,
            )
            .unwrap(),
        };
        let bob_hop1_forward_bundle =
            humoco_market::sign_card_bundle(vec![carol_hop1_env], &bob_did, &bob_sk).unwrap();
        let sealed_hop1 =
            humoco_market::seal_slot_blob(&bob_hop1_forward_bundle, &[alice_vk], 512 * 1024)
                .unwrap();
        let opened_hop1 = humoco_market::open_slot_blob(&sealed_hop1, &alice_x_sk)
            .unwrap()
            .unwrap();
        let mut store_hop1 = humoco_market::CardStore::default();
        let (rejected_cnt, _, _) = super::card_sync::import_decrypted_card_bundle(
            opened_hop1,
            "https://bob.example/d",
            now,
            100,
            &alice_svc,
            &mut store_hop1,
            &mut StoredSyncState::default(),
            &mut crate::models::FrontendAddressBook::default(),
            &mut false,
        );
        assert_eq!(rejected_cnt, 0);
        assert!(!store_hop1.cards.contains_key(&carol_did));

        // 3. Tampered CardBundle inside raw SlotPayload MUST fail closed in open_slot_blob AND direct import.
        let mut tampered_spoof_did = forwarded_bundle.clone();
        tampered_spoof_did.writer_did = alice_did.clone();
        let tampered_payload = serde_json::to_vec(&tampered_spoof_did).unwrap();
        let tampered_sealed =
            humoco_market::seal_slot_payload(&tampered_payload, &[alice_vk], 512 * 1024).unwrap();
        let tamper_err = humoco_market::open_slot_blob(&tampered_sealed, &alice_x_sk)
            .expect_err("open_slot_blob must reject CardBundle with spoofed writer_did");
        assert!(
            matches!(
                &tamper_err,
                humoco_market::MarketError::Crypto(msg)
                    if msg.contains("CardBundle writer signature verification failed")
            ),
            "unexpected error: {tamper_err:?}"
        );
        let mut store_tampered = humoco_market::CardStore::default();
        let (tampered_cnt, _, _) = super::card_sync::import_decrypted_card_bundle(
            tampered_spoof_did,
            "https://evil.example/d",
            now,
            100,
            &alice_svc,
            &mut store_tampered,
            &mut StoredSyncState::default(),
            &mut crate::models::FrontendAddressBook::default(),
            &mut false,
        );
        assert_eq!(tampered_cnt, 0);
        assert!(store_tampered.cards.is_empty());
    }

    fn seed_overview_status_fixtures(
        state: &AppState,
        bob_did: &str,
        admin_pubkey: &str,
        pw: &str,
    ) {
        let mut s = state.service.lock().unwrap();
        let mut admin_rec = super::admin::load_stored_sync_admin_opt(&mut s, Some(pw))
            .unwrap()
            .unwrap();
        admin_rec.descriptor.write_url = "https://own.example/sync.php".to_string();
        admin_rec.descriptor.read_url = "https://own.example/d-own".to_string();
        let mut batch = crate::state::ProfileBatchCommit::new();
        batch.sync_admin(admin_rec);
        batch.sync_state(StoredSyncState {
            last_upload_at: Some(1_700_000_100),
            last_poll_at: Some(1_700_000_250),
            ..Default::default()
        });
        batch.commit(state, &mut s, Some(pw)).unwrap();

        let mk_sel =
            |w: &str, r: &str, pub_byte: u8, status: &str, fails: u32| FrontendSyncDescriptor {
                write_url: w.to_string(),
                read_url: r.to_string(),
                drop_pub: if pub_byte == 0 {
                    String::new()
                } else {
                    crate::test_support::test_ed25519_pub_hex(pub_byte)
                },
                status: status.to_string(),
                fail_count: fails,
                ..Default::default()
            };
        let overlap_pending = mk_sel(
            "https://pending-a.example/sync.php",
            "https://pending-a.example/d",
            0x45,
            "pending_auth",
            0,
        );
        let distinct_pending = mk_sel(
            "https://pending-b.example/sync.php",
            "https://pending-b.example/d",
            0x46,
            "pending_auth",
            0,
        );
        let empty_pending = FrontendSyncDescriptor {
            status: "pending_auth".to_string(),
            ..Default::default()
        };

        state
            .mutate_security_policy(&mut s, Some(pw), |p| {
                p.market_selected_syncs = vec![
                    FrontendSyncDescriptor {
                        write_url: "https://own.example/sync.php".to_string(),
                        read_url: "https://own.example/d-own".to_string(),
                        drop_pub: admin_pubkey.to_string(),
                        status: "active".to_string(),
                        ..Default::default()
                    },
                    mk_sel(
                        "https://friend1.example/sync.php",
                        "https://friend1.example/d",
                        0x41,
                        "active",
                        0,
                    ),
                    mk_sel(
                        "https://friend2.example/sync.php",
                        "https://friend2.example/d",
                        0x47,
                        "active",
                        0,
                    ),
                    mk_sel(
                        "https://friend3.example/sync.php",
                        "https://friend3.example/d",
                        0x48,
                        "active",
                        0,
                    ),
                    mk_sel("https://empty-read.example/sync.php", "", 0x42, "active", 0),
                    mk_sel(
                        "https://empty-pub.example/sync.php",
                        "https://empty-pub.example/d",
                        0,
                        "active",
                        0,
                    ),
                    mk_sel(
                        "https://failing.example/sync.php",
                        "https://failing.example/d",
                        0x43,
                        "active",
                        1,
                    ),
                    mk_sel(
                        "https://unreach.example/sync.php",
                        "https://unreach.example/d",
                        0x44,
                        "unreachable",
                        0,
                    ),
                    overlap_pending.clone(),
                    empty_pending.clone(),
                ];
                let mk_pub = |w: &str, enabled: bool, ch: Vec<&str>, status: &str, seed: u8| {
                    crate::settings::StoredPublicSync {
                        write_url: w.into(),
                        read_url: format!("{w}-d"),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(seed),
                        access_pubkey: crate::test_support::test_ed25519_pub_hex(seed + 0x10),
                        enabled,
                        authorized_channels: ch.into_iter().map(str::to_string).collect(),
                        status: status.into(),
                        ..Default::default()
                    }
                };
                p.public_syncs = vec![
                    mk_pub(
                        "https://pub1.example/sync.php",
                        true,
                        vec!["card"],
                        "active",
                        0x51,
                    ),
                    mk_pub(
                        "https://pub-disabled.example/sync.php",
                        false,
                        vec!["card"],
                        "active",
                        0x52,
                    ),
                    mk_pub(
                        "https://pub-pending.example/sync.php",
                        true,
                        vec![],
                        "active",
                        0x53,
                    ),
                    mk_pub(
                        "https://pub-revoked-empty.example/sync.php",
                        true,
                        vec![],
                        "revoked",
                        0x54,
                    ),
                ];
            })
            .unwrap();

        state
            .save_contact(
                &mut s,
                make_contact(
                    bob_did.to_string(),
                    "Bob",
                    2,
                    vec![overlap_pending, distinct_pending],
                ),
                Some(pw),
            )
            .unwrap();
        let mut ab: crate::models::FrontendAddressBook =
            crate::state::load_store_or_default(&mut s, crate::state::STORE_ADDRESS_BOOK, Some(pw))
                .unwrap();
        ab.contacts
            .values_mut()
            .next()
            .unwrap()
            .syncs
            .push(empty_pending);
        let mut ab_batch = crate::state::ProfileBatchCommit::new();
        ab_batch.contacts(ab);
        ab_batch.commit(state, &mut s, Some(pw)).unwrap();
    }

    #[test]
    fn test_sync_error_tracker_and_overview_status_counts() {
        let base_dir = TempDirGuard(temp_test_dir("sync_error_and_overview"));
        let pw = "TestPassword123!";
        let state = create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            pw,
        ));
        let bob_did = setup_test_app(&base_dir.0.join("bob"), "Bob", BOB_PHRASE, pw)
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();

        let mut tracker = SyncErrorTracker::default();
        tracker.push("first err".to_string());
        tracker.record_retry_after(None);
        tracker.record_retry_after(Some(30));
        tracker.record_retry_after(Some(120));
        tracker.record_retry_after(Some(60));
        tracker.record_sync_error(
            &state,
            "https://rate-limited.example/sync.php",
            &crate::sync_client::SyncClientError::RateLimited {
                status: 429,
                retry_after_secs: 240,
                context: String::new(),
                snippet: String::new(),
            },
            "second err".to_string(),
        );
        assert_eq!(tracker.errors, vec!["first err", "second err"]);
        assert_eq!(tracker.max_retry_after_secs, Some(240));
        assert!(state.is_origin_cooling_down(
            "https://rate-limited.example/sync.php",
            std::time::Instant::now()
        ));

        let draft =
            prepare_sync_setup_impl(None, None, None, None, None, Some(pw.to_string()), &state)
                .unwrap();
        let pending_overview = get_sync_overview_status_impl(Some(pw.to_string()), &state).unwrap();
        assert!(!pending_overview.has_own_sync);
        assert_eq!(pending_overview.pending_count, 1);
        assert_eq!(pending_overview.connected_count, 0);

        seed_overview_status_fixtures(&state, &bob_did, &draft.admin_pubkey, pw);

        let overview = get_sync_overview_status_impl(Some(pw.to_string()), &state).unwrap();
        assert!(overview.has_own_sync);
        assert_eq!(overview.friend_syncs, 3);
        assert_eq!(overview.public_syncs, 1);
        assert_eq!(overview.connected_count, 5);
        assert_eq!(overview.pending_count, 1);
        assert_eq!(overview.pending_auth_count, 2);
        assert_eq!(overview.failing_count, 2);
        assert_eq!(overview.last_sync_at, Some(1_700_000_250));

        // With an unlocked active session and empty RAM caches, None password still reads live store.
        state
            .service
            .lock()
            .unwrap()
            .unlock_session(pw, 600)
            .unwrap();
        *state.profile_caches.lock().unwrap() = None;
        let active_no_pw = get_sync_overview_status_impl(None, &state).unwrap();
        assert_eq!(active_no_pw.friend_syncs, 3);
        assert_eq!(active_no_pw.connected_count, 5);
    }

    async fn setup_wave3_two_user_pair(
        dir_tag: &str,
        password: &str,
    ) -> (
        TempDirGuard,
        AppState,
        AppState,
        MockSyncServer,
        FrontendSyncDescriptor,
        String,
    ) {
        let dir = TempDirGuard(temp_test_dir(dir_tag));
        let alice_state = create_test_state(setup_test_app(
            &dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));
        let bob_state = create_test_state(setup_test_app(
            &dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        ));
        let alice_did = wallet_did(&alice_state);
        let bob_did = wallet_did(&bob_state);
        let can_alice = canonicalize_did(&alice_did).unwrap();

        let policy_dto = Some(FrontendMemberPolicyDto {
            direct_min: 1,
            hop2_enabled: true,
            bridge_min: 1,
            hop2_min: 1,
        });
        let (_draft, server, fin) =
            setup_finalized_server(&alice_state, password, policy_dto, Some(300), None).await;
        for st in [&alice_state, &bob_state] {
            select_sync_target(st, password, fin.descriptor.clone(), Some(true));
        }
        save_contact_for(
            &alice_state,
            password,
            make_contact(bob_did, "Bob", 2, vec![]),
        );
        save_contact_for(
            &bob_state,
            password,
            make_contact(alice_did, "Alice", 2, vec![]),
        );

        save_my_market_profile_impl(
            FrontendSaveMyMarketProfileRequest {
                profile: FrontendUserProfile {
                    first_name: Some("Alice".into()),
                    ..Default::default()
                },
                visibility: CardFieldVisibility::default(),
                skills: vec![],
                max_hops: 2,
                validity_years: 1,
                allow_inquiries: true,
                published: Some(true),
            },
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        upsert_ad_impl(
            FrontendAdInput {
                id: None,
                kind: humoco_market::AdKind::Offer,
                category: Default::default(),
                title: "Sourdough Bread".to_string(),
                text: None,
                pricing: Some("5 M".to_string()),
                duration_days: 90,
                allow_inquiries: true,
                is_remote: false,
                image_webp_data_uri: None,
                event_at: None,
                event_all_day: false,
                published: Some(true),
            },
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        assert!(
            sync_market_ok(&alice_state, true, password)
                .await
                .uploaded_to
                >= 1
        );
        (
            dir,
            alice_state,
            bob_state,
            server,
            fin.descriptor,
            can_alice,
        )
    }

    #[tokio::test]
    async fn wave3_two_user_echo_suppressed() {
        let password = "TestPassword123!";
        let (_dir, alice_state, bob_state, server, desc, can_alice) =
            setup_wave3_two_user_pair("wave3_two_user_echo", password).await;
        let bob_did = wallet_did(&bob_state);

        let bob_first = sync_market_ok(&bob_state, false, password).await;
        assert_eq!(bob_first.imported_cards, 1);
        assert_eq!(bob_first.new_ads, 1);

        let card_slots_before: std::collections::BTreeMap<String, Vec<u8>> = server
            .slots
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, _)| k.ends_with(".card"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        assert_eq!(card_slots_before.len(), 1);
        let bob_up = sync_market_ok(&bob_state, true, password).await;
        assert_eq!(bob_up.imported_cards, 0);
        let card_slots_after: std::collections::BTreeMap<String, Vec<u8>> = server
            .slots
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, _)| k.ends_with(".card"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        assert_eq!(
            card_slots_after, card_slots_before,
            "Bob must suppress sender-side card upload when Alice is the sole reader"
        );

        crate::services::market_service::clear_app_notices_impl(
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        let alice_echo_check = sync_market_ok(&alice_state, false, password).await;
        assert_eq!(alice_echo_check.imported_cards, 0);
        assert_eq!(alice_echo_check.new_ads, 0);
        let alice_notices = crate::services::market_service::get_app_notices_impl(
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        assert!(!alice_notices.notices.iter().any(|n| n.kind == "market"));
        assert!(!load_card_store(&alice_state, password)
            .cards
            .contains_key(&can_alice));

        // Direct receiver guard: even if an external CardBundle echoes Alice's own card back, Alice ignores it
        let alice_own_wire = {
            let mut s = alice_state.service.lock().unwrap();
            let prof = crate::services::market_service::load_own_market_profile_state(
                &alice_state,
                &mut s,
                Some(password),
            )
            .unwrap();
            humoco_market::render_wire(
                prof.last_card.as_ref().unwrap(),
                1,
                humoco_market::WireFilter::Full,
            )
            .unwrap()
        };
        let bob_sk = {
            let s = bob_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap()
        };
        let spoof_echo_bundle = humoco_market::sign_card_bundle(
            vec![humoco_market::CardEnvelope {
                hops: 1,
                card_wire: alice_own_wire,
            }],
            &bob_did,
            &bob_sk,
        )
        .unwrap();
        let s = alice_state.service.lock().unwrap();
        let mut empty_store = humoco_market::CardStore::default();
        let (imp, tomb, ads) = super::card_sync::import_decrypted_card_bundle(
            spoof_echo_bundle,
            &desc.read_url,
            sync_client::current_unix_timestamp(),
            100,
            &s,
            &mut empty_store,
            &mut StoredSyncState::default(),
            &mut crate::models::FrontendAddressBook::default(),
            &mut false,
        );
        assert_eq!((imp, tomb, ads), (0, 0, 0));
        assert!(empty_store.cards.is_empty());
    }

    #[tokio::test]
    async fn wave3_tombstone_notice_suppressed() {
        let password = "TestPassword123!";
        let (_dir, alice_state, bob_state, _server, _desc, can_alice) =
            setup_wave3_two_user_pair("wave3_tombstone_notice", password).await;

        assert_eq!(
            sync_market_ok(&bob_state, false, password)
                .await
                .imported_cards,
            1
        );
        crate::services::market_service::clear_app_notices_impl(
            Some(password.to_string()),
            &bob_state,
        )
        .unwrap();

        set_card_published_impl(false, Some(password.to_string()), &alice_state)
            .await
            .unwrap();
        assert!(
            sync_market_ok(&alice_state, true, password)
                .await
                .uploaded_to
                >= 1
        );
        let bob_tomb = sync_market_ok(&bob_state, false, password).await;
        assert_eq!(bob_tomb.imported_cards, 0);
        assert_eq!(bob_tomb.applied_tombstones, 1);
        assert_eq!(bob_tomb.new_ads, 0);
        let bob_notices = crate::services::market_service::get_app_notices_impl(
            Some(password.to_string()),
            &bob_state,
        )
        .unwrap();
        assert!(!bob_notices.notices.iter().any(|n| n.kind == "market"));
        assert!(
            !get_market_view_impl(Some(password.to_string()), &bob_state)
                .unwrap()
                .people
                .iter()
                .any(|p| p.did == can_alice)
        );
    }

    fn seed_forwarded_peers_for_delta_test(alice_state: &AppState, count: u8, password: &str) {
        let now = sync_client::current_unix_timestamp();
        let mut store = load_card_store(alice_state, password);
        for idx in 1..=count {
            let peer_sk = ed25519_dalek::SigningKey::from_bytes(&[idx.saturating_add(40); 32]);
            let peer_did =
                human_money_core::crypto::create_user_id(&peer_sk.verifying_key()).unwrap();
            let peer_card = humoco_market::sign_sd_card(
                humoco_market::CardPayloadInput {
                    did: peer_did.clone(),
                    v: 1,
                    valid_until: now + 86_400 * 30,
                    max_hops: 3,
                    ad_count: 0,
                    allow_inquiries: false,
                    drops: Vec::new(),
                    cosigner_veto_pub: None,
                },
                vec![
                    (
                        humoco_market::CardItem::Name {
                            first_name: Some(format!("Forward Peer {}", idx)),
                            last_name: Some("Tester".repeat(6)),
                        },
                        3,
                    ),
                    (
                        humoco_market::CardItem::Skill(humoco_market::Skill {
                            title: format!("Craftsmanship {}", idx),
                            text: Some("Repair and maintenance services ".repeat(4)),
                            pricing: Some("10 M/h".to_string()),
                            is_remote: false,
                        }),
                        3,
                    ),
                ],
                &peer_sk,
            )
            .unwrap();
            let peer_wire =
                humoco_market::render_wire(&peer_card, 1, humoco_market::WireFilter::Full).unwrap();
            let outcome = humoco_market::accept_envelope(
                &mut store,
                &humoco_market::CardEnvelope {
                    card_wire: peer_wire,
                    hops: 1,
                },
                now,
                100,
                None,
                &|_| false,
            );
            assert!(matches!(
                outcome,
                humoco_market::AcceptOutcome::Accepted { .. }
            ));
        }
        let mut s = alice_state.service.lock().unwrap();
        crate::state::save_store(
            &mut s,
            crate::state::STORE_MARKET_CARDS,
            &store,
            Some(password),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn wave3_targeted_evicted_readers_unblocks_deltas_and_evicts_deleted_readers() {
        let dir = TempDirGuard(temp_test_dir("wave3_targeted_evicted"));
        let password = "TestPassword123!";
        let alice_state = create_test_state(setup_test_app(
            &dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));
        let bob_state = create_test_state(setup_test_app(
            &dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            password,
        ));
        let eve_state = create_test_state(setup_test_app(
            &dir.0.join("eve"),
            "Eve",
            READER1_PHRASE,
            password,
        ));
        let dave_state = create_test_state(setup_test_app(
            &dir.0.join("dave"),
            "Dave",
            CHARLIE_PHRASE,
            password,
        ));

        let bob_did = wallet_did(&bob_state);
        let eve_did = wallet_did(&eve_state);
        let dave_did = wallet_did(&dave_state);
        let bob_pk_hex = hex::encode(
            human_money_core::crypto::get_pubkey_from_user_id(&bob_did)
                .unwrap()
                .as_bytes(),
        );
        let eve_pk_hex = hex::encode(
            human_money_core::crypto::get_pubkey_from_user_id(&eve_did)
                .unwrap()
                .as_bytes(),
        );

        let (_draft, _server, fin) =
            setup_finalized_server(&alice_state, password, None, Some(300), None).await;
        let write_key =
            crate::services::sync_endpoints::normalize_sync_url(&fin.descriptor.write_url);
        select_sync_target(&alice_state, password, fin.descriptor.clone(), Some(true));

        // Save trusted Bob (2), level-0 Eve (0), and unrated Dave (None)
        save_contact_for(
            &alice_state,
            password,
            make_contact(bob_did.clone(), "Bob", 2, vec![]),
        );
        save_contact_for(
            &alice_state,
            password,
            make_contact(eve_did, "Eve", 0, vec![]),
        );
        let mut unrated_dave = make_contact(dave_did, "Dave", 0, vec![]);
        unrated_dave.trust_level = None;
        save_contact_for(&alice_state, password, unrated_dave);

        save_my_market_profile_impl(
            FrontendSaveMyMarketProfileRequest {
                profile: FrontendUserProfile {
                    first_name: Some("Alice".into()),
                    ..Default::default()
                },
                visibility: CardFieldVisibility::default(),
                skills: vec![],
                max_hops: 2,
                validity_years: 3,
                allow_inquiries: true,
                published: Some(true),
            },
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        seed_forwarded_peers_for_delta_test(&alice_state, 25, password);

        // Round 1: active Base upload; card_shared_readers_until tracks ONLY Bob (never unrated/level-0 Eve/Dave)
        assert!(
            sync_market_ok(&alice_state, false, password)
                .await
                .uploaded_to
                >= 1
        );
        let ss1: StoredSyncState = {
            let mut s = alice_state.service.lock().unwrap();
            crate::state::load_store_or_default(
                &mut s,
                crate::state::STORE_MARKET_SYNC,
                Some(password),
            )
            .unwrap()
        };
        assert!(ss1.card_shared_readers_until.contains_key(&bob_pk_hex));
        assert!(!ss1.card_shared_readers_until.contains_key(&eve_pk_hex));
        assert_eq!(ss1.card_shared_readers_until.len(), 1);

        // Round 2: update card skill -> Delta upload succeeds despite level-0 Eve & unrated Dave in AddressBook!
        save_my_market_profile_impl(
            FrontendSaveMyMarketProfileRequest {
                profile: FrontendUserProfile {
                    first_name: Some("Alice Updated".into()),
                    ..Default::default()
                },
                visibility: CardFieldVisibility::default(),
                skills: vec![],
                max_hops: 2,
                validity_years: 3,
                allow_inquiries: true,
                published: Some(true),
            },
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        assert!(
            sync_market_ok(&alice_state, false, password)
                .await
                .uploaded_to
                >= 1
        );
        let ss2: StoredSyncState = {
            let mut s = alice_state.service.lock().unwrap();
            crate::state::load_store_or_default(
                &mut s,
                crate::state::STORE_MARKET_SYNC,
                Some(password),
            )
            .unwrap()
        };
        assert_eq!(
            ss2.card_delta_active_by_write_url.get(&write_key).copied(),
            Some(true),
            "level-0/unrated contacts must NOT block delta uploads"
        );

        // Round 3: delete previously shared Bob -> Bob enters evicted_reader_keys and gets 30d tombstone cap
        {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .delete_contact(&mut s, &bob_did, Some(password))
                .unwrap();
        }
        assert!(
            sync_market_ok(&alice_state, false, password)
                .await
                .uploaded_to
                >= 1
        );
        let now_after = sync_client::current_unix_timestamp();
        let ss3: StoredSyncState = {
            let mut s = alice_state.service.lock().unwrap();
            crate::state::load_store_or_default(
                &mut s,
                crate::state::STORE_MARKET_SYNC,
                Some(password),
            )
            .unwrap()
        };
        let bob_evict_until = ss3
            .card_shared_readers_until
            .get(&bob_pk_hex)
            .copied()
            .expect("evicted Bob must stay capped for 30d tombstone delivery");
        assert!(
            bob_evict_until <= now_after + 30 * 86_400 + 60,
            "evicted reader TTL must be capped to <= 30d (not 3y valid_until), got {}",
            bob_evict_until.saturating_sub(now_after)
        );
    }

    #[tokio::test]
    async fn wave5_probe_contact_syncs_reprobes_pending_when_below_three_healthy() {
        let base_dir = TempDirGuard(temp_test_dir("wave5_reprobe_below_3"));
        let password = "TestPassword123!";
        let bob_service = setup_test_app(&base_dir.0.join("bob"), "Bob", BOB_PHRASE, password);
        let bob_state = create_test_state(bob_service);

        let server_admin_pub = crate::test_support::test_ed25519_pub_hex(0x27);
        let server =
            MockSyncServer::start("reprobe_data".to_string(), server_admin_pub.clone()).await;

        // Bob has only 1 healthy sync (< 3), so cooled-down pending_auth contact MUST be re-probed
        let healthy_sync = FrontendSyncDescriptor {
            write_url: "https://h1.example.com/sync.php".to_string(),
            read_url: "https://h1.example.com/read".to_string(),
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x28),
            status: "active".to_string(),
            last_seen_at: Some(chrono::Utc::now().timestamp() as u64),
            last_probed_at: Some(chrono::Utc::now().timestamp() as u64),
            ..Default::default()
        };
        let charlie_sk = ed25519_dalek::SigningKey::from_bytes(&[0x61u8; 32]);
        let charlie_did =
            human_money_core::crypto::create_user_id(&charlie_sk.verifying_key()).unwrap();
        let pending_sync = FrontendSyncDescriptor {
            write_url: format!("{}/sync.php", server.base_url),
            read_url: format!("{}/reprobe_data", server.base_url),
            drop_pub: server_admin_pub.clone(),
            status: "pending_auth".to_string(),
            last_probed_at: Some(1000),
            ..Default::default()
        };
        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state
                .mutate_security_policy(&mut s, Some(password), |policy| {
                    policy.market_selected_syncs.push(healthy_sync);
                })
                .unwrap();
            bob_state
                .save_contact(
                    &mut s,
                    FrontendContact {
                        did: charlie_did.to_string(),
                        profile: FrontendUserProfile::default(),
                        tags: vec![],
                        added_at: chrono::Utc::now().to_rfc3339(),
                        notes: None,
                        trust_level: Some(2),
                        desired_hops: Some(1),
                        has_peer_list: false,
                        peer_list_updated_at: None,
                        syncs: vec![pending_sync],
                        cosigner_veto_pub: None,
                    },
                    Some(password),
                )
                .unwrap();
        }
        // Grant Bob membership on mock server so probe succeeds and updates status
        let bob_sk = {
            let s = bob_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap()
        };
        let bob_stealth =
            humoco_market::derive_member_stealth_pubkey(&bob_sk, &server_admin_pub).unwrap();
        server.members.lock().unwrap().push(bob_stealth);

        let probed = probe_contact_syncs_impl(false, Some(password.to_string()), &bob_state)
            .await
            .unwrap();
        let charlie_probed = probed
            .iter()
            .find(|s| s.write_url.contains(&server.base_url))
            .unwrap();
        assert_eq!(charlie_probed.status, "active");
        assert!(charlie_probed.last_probed_at.unwrap_or(0) > 1000);
    }

    #[tokio::test]
    async fn wave5_own_sync_preserved_after_priority_reorder_pause_and_reset() {
        let base_dir = TempDirGuard(temp_test_dir("wave5_own_sync_priority"));
        let password = "TestPassword123!";
        let alice_service =
            setup_test_app(&base_dir.0.join("alice"), "Alice", ALICE_PHRASE, password);
        let alice_state = create_test_state(alice_service);

        let alice_sk = {
            let s = alice_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap()
        };
        async fn mk_test_srv(
            alice_sk: &ed25519_dalek::SigningKey,
            dir: &str,
            pk_b: u8,
            path_pfx: &str,
        ) -> (MockSyncServer, FrontendSyncDescriptor) {
            let pk = crate::test_support::test_ed25519_pub_hex(pk_b);
            let srv = MockSyncServer::start(dir.to_string(), pk.clone()).await;
            let stealth = humoco_market::derive_member_stealth_pubkey(alice_sk, &pk).unwrap();
            srv.members.lock().unwrap().push(stealth);
            let desc = FrontendSyncDescriptor {
                write_url: format!("{}{}/sync.php", srv.base_url, path_pfx),
                read_url: format!("{}/{}", srv.base_url, dir),
                drop_pub: pk,
                status: "active".to_string(),
                last_seen_at: Some(100),
                ..Default::default()
            };
            (srv, desc)
        }
        let (_own_srv, own_desc) = mk_test_srv(&alice_sk, "own_sync", 0x31, "/HuMoCo").await;
        let (_c1_srv, c1_sync) = mk_test_srv(&alice_sk, "c1_sync", 0x32, "/HuMoCo").await;
        let (_c2_srv, c2_sync) = mk_test_srv(&alice_sk, "c2_sync", 0x33, "").await;
        let (_c3_srv, c3_sync) = mk_test_srv(&alice_sk, "c3_sync", 0x34, "").await;
        let (_c4_srv, c4_sync) = mk_test_srv(&alice_sk, "c4_sync", 0x35, "").await;

        {
            let mut s = alice_state.service.lock().unwrap();
            crate::state::save_store(
                &mut s,
                crate::state::STORE_SYNC_ADMIN,
                &Some(crate::state::StoredSyncAdmin {
                    descriptor: own_desc.clone().into(),
                    sync_index: 0,
                    data_dir: "own_sync".to_string(),
                    max_members: 100,
                    max_total_storage_mb: 100,
                    max_user_storage_mb: 10,
                    policies: std::collections::BTreeMap::new(),
                    allow: vec![],
                    last_members_hash: std::collections::BTreeMap::new(),
                    revocation: None,
                }),
                Some(password),
            )
            .unwrap();
            alice_state.clear_all_caches();
            let mk_did = |b: u8| {
                let sk = ed25519_dalek::SigningKey::from_bytes(&[b; 32]);
                human_money_core::crypto::create_user_id(&sk.verifying_key()).unwrap()
            };
            for (i, (did, lvl, sync)) in [
                (mk_did(0x41), 3u8, c1_sync.clone()),
                (mk_did(0x42), 2u8, c2_sync.clone()),
                (mk_did(0x43), 1u8, c3_sync.clone()),
                (mk_did(0x44), 1u8, c4_sync.clone()),
            ]
            .into_iter()
            .enumerate()
            {
                let mut c = FrontendContact {
                    did,
                    profile: FrontendUserProfile {
                        first_name: Some(format!("C{}", i + 1)),
                        ..Default::default()
                    },
                    tags: vec![],
                    added_at: chrono::Utc::now().to_rfc3339(),
                    notes: None,
                    trust_level: Some(lvl),
                    desired_hops: Some(1),
                    has_peer_list: false,
                    peer_list_updated_at: None,
                    syncs: vec![sync],
                    cosigner_veto_pub: None,
                };
                c.syncs[0].status = "active".to_string();
                alice_state.save_contact(&mut s, c, Some(password)).unwrap();
            }
        }

        // Simulate UI reorder (which omits kind === 'own' from `syncs`) & mixed-case URL path
        set_selected_upload_syncs_with_options_impl(
            vec![c4_sync.clone(), c3_sync.clone(), c2_sync.clone()],
            Some(vec![c4_sync.write_url.clone(), c1_sync.write_url.clone()]),
            Some(vec![c2_sync.write_url.clone()]),
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();

        let (policy_after_custom, own_fe) = {
            let mut s = alice_state.service.lock().unwrap();
            (
                alice_state
                    .get_or_load_security_policy(&mut s, Some(password))
                    .unwrap(),
                crate::services::common::load_active_own_sync_descriptor(
                    &alice_state,
                    &mut s,
                    Some(password),
                ),
            )
        };
        let card_targets = channel_reader::collect_upload_targets_for_channel(
            &policy_after_custom,
            own_fe.as_ref(),
            "card",
        );
        let wot_targets = channel_reader::collect_upload_targets_for_channel(
            &policy_after_custom,
            own_fe.as_ref(),
            "wot",
        );
        assert!(
            card_targets
                .iter()
                .any(|t| t.write_url == own_desc.write_url),
            "Own Sync must remain in card upload targets"
        );
        assert!(
            wot_targets
                .iter()
                .any(|t| t.write_url == own_desc.write_url),
            "Own Sync must remain in wot upload targets"
        );
        assert!(
            !card_targets
                .iter()
                .any(|t| t.write_url == c2_sync.write_url),
            "Paused contact sync must be excluded"
        );
        assert_eq!(
            [
                card_targets[0].write_url.as_str(),
                card_targets[1].write_url.as_str(),
                card_targets[2].write_url.as_str()
            ],
            [
                c4_sync.write_url.as_str(),
                c1_sync.write_url.as_str(),
                own_desc.write_url.as_str()
            ]
        );

        // Verify collect_poll_targets & overview both include Own Sync and exclude disabled c2_sync
        let (_direct_targets, poll_index_urls) = {
            let mut s = alice_state.service.lock().unwrap();
            let ui_prefs = crate::settings::UiPreferences::default();
            channel_reader::collect_poll_targets(
                &alice_state,
                &mut s,
                &ui_prefs,
                &policy_after_custom,
                Some(password),
            )
        };
        assert!(
            poll_index_urls.contains(&own_desc.read_url),
            "Own Sync read_url must be included in poll targets"
        );
        assert!(
            !poll_index_urls.contains(&c2_sync.read_url),
            "Disabled c2_sync read_url must be excluded from poll targets"
        );
        let overview =
            get_sync_overview_status_impl(Some(password.to_string()), &alice_state).unwrap();
        assert!(overview.has_own_sync);
        assert_eq!(overview.friend_syncs, 3);

        // Reset priority (empty vec) while UI still held [c4, c3] -> backend restores c1 (WoT 3)!
        let reset_saved = set_selected_upload_syncs_with_options_impl(
            vec![c4_sync.clone(), c3_sync.clone()],
            Some(vec![]),
            Some(vec![]),
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();
        assert_eq!(reset_saved[0].write_url, c1_sync.write_url);
        let policy_reset = {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .get_or_load_security_policy(&mut s, Some(password))
                .unwrap()
        };
        let reset_card_targets = channel_reader::collect_upload_targets_for_channel(
            &policy_reset,
            own_fe.as_ref(),
            "card",
        );
        assert_eq!(
            [
                reset_card_targets[0].write_url.as_str(),
                reset_card_targets[1].write_url.as_str(),
                reset_card_targets[2].write_url.as_str()
            ],
            [
                own_desc.write_url.as_str(),
                c1_sync.write_url.as_str(),
                c2_sync.write_url.as_str()
            ]
        );
    }

    #[tokio::test]
    async fn wave5_pruned_sent_log_atomic_commit_and_use_tomb_only_retention() {
        let base_dir = TempDirGuard(temp_test_dir("wave5_sent_log_tomb"));
        let password = "TestPassword123!";
        let alice_service =
            setup_test_app(&base_dir.0.join("alice"), "Alice", ALICE_PHRASE, password);
        let alice_state = create_test_state(alice_service);
        let bob_service = setup_test_app(&base_dir.0.join("bob"), "Bob", BOB_PHRASE, password);
        let bob_state = create_test_state(bob_service);
        let (bob_uid, bob_pk_bytes) = {
            let s = bob_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| {
                (
                    id.user_id.clone(),
                    *id.signing_key.verifying_key().as_bytes(),
                )
            })
            .unwrap()
        };
        let bob_pk_hex = hex::encode(bob_pk_bytes);

        let drop_pk = crate::test_support::test_ed25519_pub_hex(0x39);
        let server = MockSyncServer::start("tomb_only".to_string(), drop_pk.clone()).await;
        let desc = FrontendSyncDescriptor {
            write_url: format!("{}/sync.php", server.base_url),
            read_url: format!("{}/tomb_only", server.base_url),
            drop_pub: drop_pk.clone(),
            status: "active".to_string(),
            ..Default::default()
        };
        let alice_sk = {
            let s = alice_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap()
        };
        let alice_stealth =
            humoco_market::derive_member_stealth_pubkey(&alice_sk, &drop_pk).unwrap();
        server.members.lock().unwrap().push(alice_stealth);

        {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .mutate_security_policy(&mut s, Some(password), |p| {
                    p.market_selected_syncs = vec![desc];
                })
                .unwrap();
        }
        save_my_market_profile_impl(
            FrontendSaveMyMarketProfileRequest {
                profile: FrontendUserProfile {
                    first_name: Some("Alice".into()),
                    ..Default::default()
                },
                visibility: CardFieldVisibility::default(),
                skills: vec![],
                max_hops: 2,
                validity_years: 3,
                allow_inquiries: true,
                published: Some(true),
            },
            Some(password.to_string()),
            &alice_state,
        )
        .unwrap();
        // Bob only exists in CardStore.sent_log (0 active readers -> use_tomb_only_uploaded == true)
        {
            let mut s = alice_state.service.lock().unwrap();
            let mut store = alice_state
                .load_card_store_or_cached(&mut s, Some(password))
                .unwrap();
            humoco_market::mark_sent(&mut store, &bob_uid, 1);
            alice_state
                .save_card_store(&mut s, &store, Some(password))
                .unwrap();
        }

        // Sync #1: uploads tombstone slot, prunes sent_log atomically, and retains 30d entry in card_shared_readers_until
        let r1 = sync_market_ok(&alice_state, false, password).await;
        assert_eq!(r1.uploaded_to, 1);
        assert!(!server.slots.lock().unwrap().is_empty());
        let ss1: StoredSyncState = {
            let mut s = alice_state.service.lock().unwrap();
            crate::state::load_store_or_default(
                &mut s,
                crate::state::STORE_MARKET_SYNC,
                Some(password),
            )
            .unwrap()
        };
        assert!(
            ss1.card_shared_readers_until.contains_key(&bob_pk_hex),
            "sent_log-only evicted reader must remain in card_shared_readers_until for 30d"
        );
        let store1 = load_card_store(&alice_state, password);
        assert!(!store1.sent_log.contains_key(&bob_uid));

        // Sync #2 immediately after: tombstone slot MUST NOT be deleted from server while 30d window active!
        let r2 = sync_market_ok(&alice_state, false, password).await;
        assert!(r2.errors.is_empty(), "errors: {:?}", r2.errors);
        assert!(
            !server.slots.lock().unwrap().is_empty(),
            "Tombstone slot must remain on server during 30d retention window"
        );

        // Verify merge_sync_state_3way preserves card_shared_readers_until
        let mut merged = ss1.clone();
        let mut latest = ss1.clone();
        latest
            .card_shared_readers_until
            .insert("ff".repeat(32), 9_999_999_999);
        crate::state::merge_sync_state_3way(&ss1, &mut merged, &latest);
        assert_eq!(
            merged
                .card_shared_readers_until
                .get(&"ff".repeat(32))
                .copied(),
            Some(9_999_999_999)
        );
    }

    #[tokio::test]
    async fn wave5_probe_reprobes_below_three_with_paused_sync_and_preserves_top3_behind_unreachable(
    ) {
        let base_dir = TempDirGuard(temp_test_dir("wave5_paused_and_unreachable_top3"));
        let password = "TestPassword123!";
        let alice_state = create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            password,
        ));
        let alice_sk = {
            let s = alice_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap()
        };
        let mk_local = |idx: u8| FrontendSyncDescriptor {
            write_url: format!("https://h{}.example.com/sync.php", idx),
            read_url: format!("https://h{}.example.com/read", idx),
            drop_pub: crate::test_support::test_ed25519_pub_hex(0x90 + idx),
            status: "active".to_string(),
            last_seen_at: Some(chrono::Utc::now().timestamp() as u64),
            last_probed_at: Some(chrono::Utc::now().timestamp() as u64),
            ..Default::default()
        };

        let pending_pk = crate::test_support::test_ed25519_pub_hex(0x9a);
        let pending_srv =
            MockSyncServer::start("pending_reprobe".to_string(), pending_pk.clone()).await;
        pending_srv
            .members
            .lock()
            .unwrap()
            .push(humoco_market::derive_member_stealth_pubkey(&alice_sk, &pending_pk).unwrap());
        let bob_sk = ed25519_dalek::SigningKey::from_bytes(&[0x62u8; 32]);
        let bob_did = human_money_core::crypto::create_user_id(&bob_sk.verifying_key()).unwrap();
        let pending_desc = FrontendSyncDescriptor {
            write_url: format!("{}/sync.php", pending_srv.base_url),
            read_url: format!("{}/pending_reprobe", pending_srv.base_url),
            drop_pub: pending_pk,
            status: "pending_auth".to_string(),
            last_probed_at: Some(1000),
            ..Default::default()
        };
        let paused_sync = mk_local(3);
        {
            let mut s = alice_state.service.lock().unwrap();
            alice_state
                .mutate_security_policy(&mut s, Some(password), |p| {
                    // 2 active + 1 disabled/paused -> healthy_count == 2 (< 3), must still re-probe pending contact!
                    p.market_selected_syncs = vec![mk_local(1), mk_local(2), paused_sync.clone()];
                    p.disabled_sync_urls.insert(paused_sync.write_url.clone());
                })
                .unwrap();
            alice_state
                .save_contact(
                    &mut s,
                    FrontendContact {
                        did: bob_did.clone(),
                        profile: FrontendUserProfile::default(),
                        tags: vec![],
                        added_at: chrono::Utc::now().to_rfc3339(),
                        notes: None,
                        trust_level: Some(2),
                        desired_hops: Some(1),
                        has_peer_list: false,
                        peer_list_updated_at: None,
                        syncs: vec![pending_desc],
                        cosigner_veto_pub: None,
                    },
                    Some(password),
                )
                .unwrap();
        }
        let probed = probe_contact_syncs_impl(false, Some(password.to_string()), &alice_state)
            .await
            .unwrap();
        let pending_probed = probed
            .iter()
            .find(|d| d.write_url.contains(&pending_srv.base_url))
            .unwrap();
        assert_eq!(
            pending_probed.status, "active",
            "2 active + 1 paused must still trigger non-forced re-probe"
        );

        // Now verify Pass 1/Pass 2 keeps 3 healthy authorized Contact syncs when pinned #1 is pending_auth
        let mut unreach = mk_local(4);
        unreach.status = "pending_auth".to_string();
        let mut s_devs = Vec::new();
        for (i, b) in [0x9b_u8, 0x9c, 0x9d].into_iter().enumerate() {
            let pk = crate::test_support::test_ed25519_pub_hex(b);
            let srv = MockSyncServer::start(format!("ok_{}", i), pk.clone()).await;
            srv.members
                .lock()
                .unwrap()
                .push(humoco_market::derive_member_stealth_pubkey(&alice_sk, &pk).unwrap());
            let d = FrontendSyncDescriptor {
                write_url: format!("{}/sync.php", srv.base_url),
                read_url: format!("{}/ok_{}", srv.base_url, i),
                drop_pub: pk,
                status: "active".to_string(),
                ..Default::default()
            };
            s_devs.push((srv, d));
        }
        {
            let mut s = alice_state.service.lock().unwrap();
            for (i, (_, d)) in s_devs.iter().enumerate() {
                let c_sk = ed25519_dalek::SigningKey::from_bytes(&[0x70 + i as u8; 32]);
                let c_did =
                    human_money_core::crypto::create_user_id(&c_sk.verifying_key()).unwrap();
                alice_state
                    .save_contact(
                        &mut s,
                        FrontendContact {
                            did: c_did,
                            profile: FrontendUserProfile::default(),
                            tags: vec![],
                            added_at: chrono::Utc::now().to_rfc3339(),
                            notes: None,
                            trust_level: Some(3),
                            desired_hops: Some(1),
                            has_peer_list: false,
                            peer_list_updated_at: None,
                            syncs: vec![d.clone()],
                            cosigner_veto_pub: None,
                        },
                        Some(password),
                    )
                    .unwrap();
            }
        }
        let saved = set_selected_upload_syncs_with_options_impl(
            vec![unreach.clone()],
            Some(vec![
                unreach.write_url.clone(),
                s_devs[0].1.write_url.clone(),
                s_devs[1].1.write_url.clone(),
                s_devs[2].1.write_url.clone(),
            ]),
            None,
            Some(password.to_string()),
            &alice_state,
        )
        .await
        .unwrap();
        assert_eq!(saved.len(), 3);
        assert!(
            s_devs.iter().all(|(_, d)| saved.iter().any(|s| s.write_url == d.write_url)),
            "all 3 healthy authorized Contact syncs must be retained even when unreachable pinned #1 is pending_auth"
        );
    }

    #[tokio::test]
    async fn p0_private_sync_stealth_detect_promotion_and_local_remove() {
        let dir = TempDirGuard(temp_test_dir("p0_private_stealth_promo"));
        let pw = "StrongPassword123!";
        let bob_state = create_test_state(setup_test_app(&dir.0, "Bob", BOB_PHRASE, pw));
        let drop_pub = crate::test_support::test_ed25519_pub_hex(0x9e);
        let srv = MockSyncServer::start("d-priv".to_string(), drop_pub.clone()).await;
        let wurl = format!("{}/sync.php", srv.base_url);
        let rurl = format!("{}/d-priv", srv.base_url);

        // 1. Before operator approves Bob: private server (register_url = None) -> pending_auth with empty access_pubkey
        let saved_pending = save_public_sync_impl(
            wurl.clone(),
            rurl.clone(),
            drop_pub.clone(),
            None,
            true,
            Some(pw.to_string()),
            &bob_state,
        )
        .await
        .unwrap();
        assert!(saved_pending.authorized_channels.is_empty());
        assert!(saved_pending.access_pubkey.is_empty());
        {
            let mut s = bob_state.lock_service().unwrap();
            let pol = bob_state
                .get_or_load_security_policy(&mut s, Some(pw))
                .unwrap();
            assert_eq!(pol.public_syncs.len(), 1);
            assert_eq!(pol.public_syncs[0].status, "pending_auth");
            assert!(pol.public_syncs[0].access_pubkey.is_empty());
            assert!(pol.market_selected_syncs.is_empty());
        }

        // 2. Deleting private pending_auth locally must not call remote DELETE with empty access_pubkey
        remove_public_sync_impl(wurl.clone(), true, Some(pw.to_string()), &bob_state)
            .await
            .unwrap();
        {
            let mut s = bob_state.lock_service().unwrap();
            let pol = bob_state
                .get_or_load_security_policy(&mut s, Some(pw))
                .unwrap();
            assert!(pol.public_syncs.is_empty());
        }

        // 3. Re-add pending, then operator adds Bob's stealth pubkey; re-save promotes to market_selected_syncs
        save_public_sync_impl(
            wurl.clone(),
            rurl.clone(),
            drop_pub.clone(),
            None,
            true,
            Some(pw.to_string()),
            &bob_state,
        )
        .await
        .unwrap();

        let bob_stealth = {
            let s = bob_state.lock_service().unwrap();
            let bsk = s
                .with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap();
            humoco_market::derive_member_stealth_pubkey(&bsk, &drop_pub).unwrap()
        };
        srv.members.lock().unwrap().push(bob_stealth);

        let probed = probe_public_sync_impl(wurl.clone(), Some(pw.to_string()), &bob_state)
            .await
            .unwrap();
        assert!(!probed.authorized_channels.is_empty());
        assert!(probed.access_pubkey.is_empty());

        let promoted = save_public_sync_impl(
            wurl.clone(),
            rurl.clone(),
            drop_pub.clone(),
            None,
            true,
            Some(pw.to_string()),
            &bob_state,
        )
        .await
        .unwrap();
        assert!(!promoted.authorized_channels.is_empty());

        let mut s = bob_state.lock_service().unwrap();
        let pol = bob_state
            .get_or_load_security_policy(&mut s, Some(pw))
            .unwrap();
        assert!(
            pol.public_syncs.is_empty(),
            "promoted stealth sync must be removed from public_syncs"
        );
        assert_eq!(pol.market_selected_syncs.len(), 1);
        assert_eq!(pol.market_selected_syncs[0].write_url, wurl);
        assert_eq!(pol.market_selected_syncs[0].slot_id, None);
        assert_eq!(pol.market_selected_syncs[0].status, "active");
    }

    #[tokio::test]
    async fn p1_cardstore_hop2_organic_discovery_auto_activates_filters_ssrf_and_yields_to_direct_trust(
    ) {
        let dir = TempDirGuard(temp_test_dir("p1_hop2_discovery"));
        let pw = "StrongPassword123!";
        let frank_state = create_test_state(setup_test_app(&dir.0, "Frank", CHARLIE_PHRASE, pw));
        let frank_sk = {
            let s = frank_state.lock_service().unwrap();
            s.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap()
        };

        // 1. Setup S_B (new authorized stealth sync advertised on a hop-2 card) + SSRF URL
        let sb_pub = crate::test_support::test_ed25519_pub_hex(0x41);
        let srv_sb = MockSyncServer::start("d-sb".to_string(), sb_pub.clone()).await;
        let frank_sb_stealth =
            humoco_market::derive_member_stealth_pubkey(&frank_sk, &sb_pub).unwrap();
        srv_sb.members.lock().unwrap().push(frank_sb_stealth);

        let bob_sk = ed25519_dalek::SigningKey::from_bytes(&[0x42u8; 32]);
        let bob_did = human_money_core::crypto::create_user_id(&bob_sk.verifying_key()).unwrap();
        let mut card = humoco_market::sign_sd_card(
            humoco_market::CardPayloadInput {
                did: bob_did.clone(),
                v: 1,
                valid_until: 2_000_000_000,
                max_hops: 2,
                ad_count: 0,
                allow_inquiries: true,
                drops: vec![humoco_market::DropDescriptor {
                    write_url: format!("{}/sync.php", srv_sb.base_url),
                    read_url: format!("{}/d-sb", srv_sb.base_url),
                    slot_id: None,
                    drop_pub: sb_pub.clone(),
                }],
                cosigner_veto_pub: None,
            },
            Vec::new(),
            &bob_sk,
        )
        .unwrap();
        // Inject an SSRF metadata URL before saving in CardStore to prove sanitize_untrusted_sync_descriptors blocks it
        card.payload.drops.insert(
            0,
            humoco_market::DropDescriptor {
                write_url: "https://169.254.169.254/latest/meta-data/sync.php".to_string(),
                read_url: "https://169.254.169.254/d".to_string(),
                slot_id: None,
                drop_pub: sb_pub.clone(),
            },
        );
        let mut store = humoco_market::CardStore::default();
        store.cards.insert(
            bob_did,
            humoco_market::StoredCard {
                card,
                card_wire: String::new(),
                hops: 2,
                received_at: 1_760_000_000,
            },
        );
        {
            let mut s = frank_state.lock_service().unwrap();
            crate::state::save_store(&mut s, crate::state::STORE_MARKET_CARDS, &store, Some(pw))
                .unwrap();
        }

        // Frank has 0 contacts and 0 own syncs, yet probing picks up S_B from CardStore and filters SSRF
        probe_contact_syncs_impl(false, Some(pw.to_string()), &frank_state)
            .await
            .unwrap();
        {
            let mut s = frank_state.lock_service().unwrap();
            let pol = frank_state
                .get_or_load_security_policy(&mut s, Some(pw))
                .unwrap();
            assert_eq!(pol.market_selected_syncs.len(), 1);
            assert_eq!(
                pol.market_selected_syncs[0].write_url,
                format!("{}/sync.php", srv_sb.base_url)
            );
            assert_eq!(pol.market_selected_syncs[0].slot_id, None);
            assert_eq!(pol.market_selected_syncs[0].status, "active");
        }

        // 2. Adding 3 direct Trust=3 contact syncs displaces the hop-2 (trust=0) sync cleanly
        let mut direct_srvs = Vec::new();
        let mut direct_urls = Vec::new();
        {
            for (i, b) in [0x51u8, 0x52, 0x53].into_iter().enumerate() {
                let pk = crate::test_support::test_ed25519_pub_hex(b);
                let srv = MockSyncServer::start(format!("d-dir-{i}"), pk.clone()).await;
                srv.members
                    .lock()
                    .unwrap()
                    .push(humoco_market::derive_member_stealth_pubkey(&frank_sk, &pk).unwrap());
                let c_sk = ed25519_dalek::SigningKey::from_bytes(&[0x61 + i as u8; 32]);
                let c_did =
                    human_money_core::crypto::create_user_id(&c_sk.verifying_key()).unwrap();
                let w = format!("{}/sync.php", srv.base_url);
                direct_urls.push(w.clone());
                let mut s = frank_state.lock_service().unwrap();
                frank_state
                    .save_contact(
                        &mut s,
                        FrontendContact {
                            did: c_did,
                            profile: FrontendUserProfile::default(),
                            tags: vec![],
                            added_at: chrono::Utc::now().to_rfc3339(),
                            notes: None,
                            trust_level: Some(3),
                            desired_hops: Some(1),
                            has_peer_list: false,
                            peer_list_updated_at: None,
                            syncs: vec![FrontendSyncDescriptor {
                                write_url: w,
                                read_url: format!("{}/d-dir-{i}", srv.base_url),
                                drop_pub: pk,
                                status: "unverified".to_string(),
                                ..Default::default()
                            }],
                            cosigner_veto_pub: None,
                        },
                        Some(pw),
                    )
                    .unwrap();
                direct_srvs.push(srv);
            }
        }

        probe_contact_syncs_impl(false, Some(pw.to_string()), &frank_state)
            .await
            .unwrap();
        let mut s = frank_state.lock_service().unwrap();
        let pol_after = frank_state
            .get_or_load_security_policy(&mut s, Some(pw))
            .unwrap();
        assert_eq!(pol_after.market_selected_syncs.len(), 3);
        let selected_urls: HashSet<&str> = pol_after
            .market_selected_syncs
            .iter()
            .map(|d| d.write_url.as_str())
            .collect();
        for du in &direct_urls {
            assert!(
                selected_urls.contains(du.as_str()),
                "direct trust-3 sync {du} must displace hop-2 sync"
            );
        }
        assert!(
            !selected_urls.contains(format!("{}/sync.php", srv_sb.base_url).as_str()),
            "hop-2 discovered sync must be evicted once 3 higher-trust direct syncs are active"
        );
    }

    #[tokio::test]
    async fn p0_pending_public_sync_key_pin_mismatch_blocks_promotion() {
        let dir = TempDirGuard(temp_test_dir("p0_pending_pin_mismatch"));
        let pw = "StrongPassword123!";
        let bob_state = create_test_state(setup_test_app(&dir.0, "Bob", BOB_PHRASE, pw));
        let bob_sk = {
            let s = bob_state.lock_service().unwrap();
            s.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap()
        };

        // Server serves drop_pub = KEY_B and authorizes Bob's stealth pubkey for KEY_B
        let key_a = crate::test_support::test_ed25519_pub_hex(0xa1);
        let key_b = crate::test_support::test_ed25519_pub_hex(0xb2);
        let srv = MockSyncServer::start("d-pin".to_string(), key_b.clone()).await;
        srv.members
            .lock()
            .unwrap()
            .push(humoco_market::derive_member_stealth_pubkey(&bob_sk, &key_b).unwrap());
        let wurl = format!("{}/sync.php", srv.base_url);
        let rurl = format!("{}/d-pin", srv.base_url);

        // Bob has pinned KEY_A on this URL as a pending_auth private/public sync
        {
            let mut s = bob_state.lock_service().unwrap();
            let mut pol = bob_state
                .get_or_load_security_policy(&mut s, Some(pw))
                .unwrap();
            pol.public_syncs.push(crate::settings::StoredPublicSync {
                write_url: wurl.clone(),
                read_url: rurl.clone(),
                drop_pub: key_a.clone(),
                status: "pending_auth".to_string(),
                enabled: true,
                ..Default::default()
            });
            bob_state
                .save_security_policy(&mut s, pol, Some(pw))
                .unwrap();
        }

        // A contact advertises the same URL with KEY_B
        let alice_sk = ed25519_dalek::SigningKey::from_bytes(&[0x71u8; 32]);
        let alice_did =
            human_money_core::crypto::create_user_id(&alice_sk.verifying_key()).unwrap();
        {
            let mut s = bob_state.lock_service().unwrap();
            bob_state
                .save_contact(
                    &mut s,
                    FrontendContact {
                        did: alice_did,
                        profile: FrontendUserProfile::default(),
                        tags: vec![],
                        added_at: chrono::Utc::now().to_rfc3339(),
                        notes: None,
                        trust_level: Some(3),
                        desired_hops: Some(1),
                        has_peer_list: false,
                        peer_list_updated_at: None,
                        syncs: vec![FrontendSyncDescriptor {
                            write_url: wurl.clone(),
                            read_url: rurl.clone(),
                            drop_pub: key_b.clone(),
                            status: "unverified".to_string(),
                            ..Default::default()
                        }],
                        cosigner_veto_pub: None,
                    },
                    Some(pw),
                )
                .unwrap();
        }

        probe_contact_syncs_impl(false, Some(pw.to_string()), &bob_state)
            .await
            .unwrap();

        let mut s = bob_state.lock_service().unwrap();
        let pol_after = bob_state
            .get_or_load_security_policy(&mut s, Some(pw))
            .unwrap();
        assert!(
            pol_after.market_selected_syncs.is_empty(),
            "key-mismatched KEY_B endpoint must not be promoted over pending_auth pinned KEY_A"
        );
        assert_eq!(pol_after.public_syncs.len(), 1);
        assert_eq!(pol_after.public_syncs[0].drop_pub, key_a);
        assert_eq!(pol_after.public_syncs[0].status, "pending_auth");
    }

    #[tokio::test]
    async fn p0_save_public_sync_stealth_respects_max_card_drops_and_pinned_public_key() {
        let dir = TempDirGuard(temp_test_dir("p0_save_stealth_cap_pin"));
        let pw = "StrongPassword123!";
        let bob_state = create_test_state(setup_test_app(&dir.0, "Bob", BOB_PHRASE, pw));
        let bob_sk = {
            let s = bob_state.lock_service().unwrap();
            s.with_wallet_and_identity(|_, id| id.signing_key.clone())
                .unwrap()
        };

        // Pre-populate 3 active market_selected_syncs (at MAX_CARD_DROPS = 3)
        let mut existing_srvs = Vec::new();
        {
            let mut pol_entries = Vec::new();
            for (i, b) in [0xc1u8, 0xc2, 0xc3].into_iter().enumerate() {
                let pk = crate::test_support::test_ed25519_pub_hex(b);
                let srv = MockSyncServer::start(format!("d-cap-{i}"), pk.clone()).await;
                pol_entries.push(FrontendSyncDescriptor {
                    write_url: format!("{}/sync.php", srv.base_url),
                    read_url: format!("{}/d-cap-{i}", srv.base_url),
                    drop_pub: pk,
                    status: "active".to_string(),
                    last_probed_at: Some(100),
                    ..Default::default()
                });
                existing_srvs.push(srv);
            }
            let mut s = bob_state.lock_service().unwrap();
            let mut pol = bob_state
                .get_or_load_security_policy(&mut s, Some(pw))
                .unwrap();
            pol.market_selected_syncs = pol_entries;
            bob_state
                .save_security_policy(&mut s, pol, Some(pw))
                .unwrap();
        }

        // 1. Stealth-saving a 4th sync must keep market_selected_syncs.len() <= MAX_CARD_DROPS (3)
        let pk4 = crate::test_support::test_ed25519_pub_hex(0xc4);
        let srv4 = MockSyncServer::start("d-cap-3".to_string(), pk4.clone()).await;
        srv4.members
            .lock()
            .unwrap()
            .push(humoco_market::derive_member_stealth_pubkey(&bob_sk, &pk4).unwrap());
        let w4 = format!("{}/sync.php", srv4.base_url);
        let r4 = format!("{}/d-cap-3", srv4.base_url);
        save_public_sync_impl(
            w4.clone(),
            r4.clone(),
            pk4,
            None,
            true,
            Some(pw.to_string()),
            &bob_state,
        )
        .await
        .unwrap();

        {
            let mut s = bob_state.lock_service().unwrap();
            let pol = bob_state
                .get_or_load_security_policy(&mut s, Some(pw))
                .unwrap();
            assert_eq!(
                pol.market_selected_syncs.len(),
                humoco_market::MAX_CARD_DROPS
            );
            assert!(
                pol.market_selected_syncs.iter().any(|d| d.write_url == w4),
                "newly saved stealth sync must occupy a bounded slot"
            );
        }

        // 2. Saving a stealth sync matching a pending_auth URL with a mismatched drop_pub must fail
        let key_old = crate::test_support::test_ed25519_pub_hex(0xd1);
        let key_new = crate::test_support::test_ed25519_pub_hex(0xd2);
        let srv_pin = MockSyncServer::start("d-pin2".to_string(), key_new.clone()).await;
        srv_pin
            .members
            .lock()
            .unwrap()
            .push(humoco_market::derive_member_stealth_pubkey(&bob_sk, &key_new).unwrap());
        let w_pin = format!("{}/sync.php", srv_pin.base_url);
        let r_pin = format!("{}/d-pin2", srv_pin.base_url);
        {
            let mut s = bob_state.lock_service().unwrap();
            let mut pol = bob_state
                .get_or_load_security_policy(&mut s, Some(pw))
                .unwrap();
            pol.public_syncs.push(crate::settings::StoredPublicSync {
                write_url: w_pin.clone(),
                read_url: r_pin.clone(),
                drop_pub: key_old.clone(),
                status: "pending_auth".to_string(),
                enabled: true,
                ..Default::default()
            });
            bob_state
                .save_security_policy(&mut s, pol, Some(pw))
                .unwrap();
        }

        let err = save_public_sync_impl(
            w_pin,
            r_pin,
            key_new,
            None,
            true,
            Some(pw.to_string()),
            &bob_state,
        )
        .await
        .unwrap_err();
        assert!(
            err.message.contains("key pin mismatch"),
            "expected key pin mismatch error, got: {}",
            err.message
        );
    }

    #[tokio::test]
    async fn offline_no_sync_does_not_advance_last_poll_or_last_sync_at() {
        let dir = TempDirGuard(temp_test_dir("offline_no_sync_timestamps"));
        let pw = "StrongPassword123!";
        let bob_state = create_test_state(setup_test_app(&dir.0, "Bob", BOB_PHRASE, pw));

        let res = sync_market_channels_impl(None, None, Some(pw.to_string()), &bob_state)
            .await
            .unwrap();
        assert_eq!(res.polled_syncs, 0);
        assert_eq!(res.uploaded_to, 0);

        {
            let mut s = bob_state.lock_service().unwrap();
            let sync_state_opt: Option<StoredSyncState> =
                crate::state::load_store_opt(&mut s, STORE_MARKET_SYNC, Some(pw)).unwrap();
            assert_eq!(
                sync_state_opt, None,
                "unchanged sync_state must not be persisted on offline ticks"
            );

            let notices_opt: Option<crate::models::StoredAppNotices> =
                crate::state::load_store_opt(&mut s, STORE_APP_NOTICES, Some(pw)).unwrap();
            assert_eq!(
                notices_opt, None,
                "STORE_APP_NOTICES must not be written when no sync occurred"
            );
        }

        let overview = get_sync_overview_status_impl(Some(pw.to_string()), &bob_state).unwrap();
        assert_eq!(overview.connected_count, 0);
        assert_eq!(overview.failing_count, 0);
        assert_eq!(overview.last_sync_at, None);
    }

    #[test]
    fn get_sync_overview_status_filters_last_sync_at_by_connected_or_failing() {
        let dir = TempDirGuard(temp_test_dir("overview_last_sync_at_filter"));
        let pw = "StrongPassword123!";
        let bob_state = create_test_state(setup_test_app(&dir.0, "Bob", BOB_PHRASE, pw));

        let seeded_ts = 1_700_000_123u64;
        {
            let mut s = bob_state.lock_service().unwrap();
            let sync_state = StoredSyncState {
                last_poll_at: Some(seeded_ts),
                ..Default::default()
            };
            bob_state
                .save_sync_state(&mut s, &sync_state, Some(pw))
                .unwrap();

            // Even with a pending_public_sync (pending_count == 1), connected==0 && failing==0 -> None
            bob_state
                .mutate_security_policy(&mut s, Some(pw), |pol| {
                    pol.public_syncs.push(crate::settings::StoredPublicSync {
                        write_url: "https://sync.example/sync.php".to_string(),
                        read_url: "https://sync.example/d".to_string(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0xe1),
                        status: "active".to_string(),
                        enabled: true,
                        authorized_channels: vec![],
                        ..Default::default()
                    });
                })
                .unwrap();
        }

        let pending_overview =
            get_sync_overview_status_impl(Some(pw.to_string()), &bob_state).unwrap();
        assert_eq!(pending_overview.connected_count, 0);
        assert_eq!(pending_overview.failing_count, 0);
        assert_eq!(pending_overview.pending_count, 1);
        assert_eq!(pending_overview.last_sync_at, None);

        // Failing target -> failing_count == 1 -> last_sync_at exposed
        {
            let mut s = bob_state.lock_service().unwrap();
            bob_state
                .mutate_security_policy(&mut s, Some(pw), |pol| {
                    pol.public_syncs.clear();
                    pol.market_selected_syncs = vec![FrontendSyncDescriptor {
                        write_url: "https://sync.example/sync.php".to_string(),
                        read_url: "https://sync.example/d".to_string(),
                        drop_pub: crate::test_support::test_ed25519_pub_hex(0xe1),
                        status: "unreachable".to_string(),
                        fail_count: 1,
                        ..Default::default()
                    }];
                })
                .unwrap();
        }

        let failing_overview =
            get_sync_overview_status_impl(Some(pw.to_string()), &bob_state).unwrap();
        assert_eq!(failing_overview.connected_count, 0);
        assert_eq!(failing_overview.failing_count, 1);
        assert_eq!(failing_overview.last_sync_at, Some(seeded_ts));

        // Connected target -> connected_count == 1 -> last_sync_at exposed
        {
            let mut s = bob_state.lock_service().unwrap();
            bob_state
                .mutate_security_policy(&mut s, Some(pw), |pol| {
                    pol.market_selected_syncs[0].status = "active".to_string();
                    pol.market_selected_syncs[0].fail_count = 0;
                })
                .unwrap();
        }

        let active_overview =
            get_sync_overview_status_impl(Some(pw.to_string()), &bob_state).unwrap();
        assert_eq!(active_overview.connected_count, 1);
        assert_eq!(active_overview.failing_count, 0);
        assert_eq!(active_overview.last_sync_at, Some(seeded_ts));
    }

    #[tokio::test]
    async fn unreachable_sync_target_does_not_advance_last_poll_or_notices_last_sync_at() {
        let dir = TempDirGuard(temp_test_dir("unreachable_sync_no_timestamp"));
        let pw = "StrongPassword123!";
        let bob_state = create_test_state(setup_test_app(&dir.0, "Bob", BOB_PHRASE, pw));

        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = closed.local_addr().unwrap().port();
        drop(closed);

        select_sync_target(
            &bob_state,
            pw,
            FrontendSyncDescriptor {
                write_url: format!("http://127.0.0.1:{closed_port}/sync.php"),
                read_url: format!("http://127.0.0.1:{closed_port}/d-dead"),
                drop_pub: crate::test_support::test_ed25519_pub_hex(0xe2),
                status: "active".to_string(),
                ..Default::default()
            },
            None,
        );

        let res = sync_market_channels_impl(None, None, Some(pw.to_string()), &bob_state)
            .await
            .unwrap();
        assert!(res.polled_syncs > 0);
        assert_eq!(res.uploaded_to, 0);
        assert!(!res.errors.is_empty());

        let mut s = bob_state.lock_service().unwrap();
        let sync_state: StoredSyncState =
            load_store_or_default(&mut s, STORE_MARKET_SYNC, Some(pw)).unwrap();
        assert_eq!(sync_state.last_poll_at, None);

        let notices: crate::models::StoredAppNotices =
            load_store_or_default(&mut s, STORE_APP_NOTICES, Some(pw)).unwrap();
        assert_eq!(notices.last_sync_at, None);
    }

    #[tokio::test]
    async fn hop2_wot_import_immediately_refreshes_admin_members_in_single_sync() {
        let base_dir = TempDirGuard(temp_test_dir("hop2_refresh_single_sync"));
        let pw = "StrongPassword123!";
        let alice_state = create_test_state(setup_test_app(
            &base_dir.0.join("alice"),
            "Alice",
            ALICE_PHRASE,
            pw,
        ));
        let bob_state = create_test_state(setup_test_app(
            &base_dir.0.join("bob"),
            "Bob",
            BOB_PHRASE,
            pw,
        ));
        let carol_state = create_test_state(setup_test_app(
            &base_dir.0.join("carol"),
            "Carol",
            CHARLIE_PHRASE,
            pw,
        ));

        let alice_did = wallet_did(&alice_state);
        let bob_did = wallet_did(&bob_state);
        let carol_did = wallet_did(&carol_state);
        let carol_sk = {
            let s = carol_state.service.lock().unwrap();
            s.with_wallet_and_identity(|_w, id| id.signing_key.clone())
                .unwrap()
        };

        let policy_dto = Some(FrontendMemberPolicyDto {
            direct_min: 2,
            hop2_enabled: true,
            bridge_min: 2,
            hop2_min: 2,
        });
        let (_draft, server, finalize_status) =
            setup_finalized_server(&alice_state, pw, policy_dto, Some(300), Some(256)).await;
        let carol_stealth =
            humoco_market::derive_member_stealth_pubkey(&carol_sk, &finalize_status.descriptor.drop_pub)
                .unwrap();

        select_sync_target(&alice_state, pw, finalize_status.descriptor.clone(), Some(true));
        select_sync_target(&bob_state, pw, finalize_status.descriptor.clone(), Some(true));

        save_contact_for(&alice_state, pw, make_contact(bob_did.clone(), "Bob", 2, vec![]));
        save_contact_for(&bob_state, pw, make_contact(alice_did.clone(), "Alice", 2, vec![]));
        save_contact_for(&bob_state, pw, make_contact(carol_did.clone(), "Carol", 2, vec![]));

        // Initial Alice sync registers Hop-1 Bob; Carol is not yet known to Alice.
        let init_res = sync_market_channels_impl(Some(true), Some(true), Some(pw.to_string()), &alice_state)
            .await
            .unwrap();
        assert!(init_res.errors.is_empty(), "init errors: {:?}", init_res.errors);
        assert!(
            !server.members.lock().unwrap().contains(&carol_stealth),
            "Carol must not be a member before Bob uploads his WoT list"
        );

        // Bob uploads his signed WoT list (trusting Carol).
        let bob_res = sync_market_channels_impl(Some(true), Some(true), Some(pw.to_string()), &bob_state)
            .await
            .unwrap();
        assert!(bob_res.uploaded_to >= 1 && bob_res.errors.is_empty());
        assert!(!server.members.lock().unwrap().contains(&carol_stealth));

        // One single Alice sync imports Bob's WoT list and immediately adds Hop-2 Carol to server members.
        let alice_res = sync_market_channels_impl(Some(true), None, Some(pw.to_string()), &alice_state)
            .await
            .unwrap();
        assert!(alice_res.errors.is_empty(), "alice errors: {:?}", alice_res.errors);
        assert!(alice_res.imported_wot_lists >= 1);
        assert!(
            server.members.lock().unwrap().contains(&carol_stealth),
            "Hop-2 Carol must be added to server members in the same sync round as WoT import"
        );
    }
}
