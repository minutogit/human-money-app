use std::collections::{HashMap, HashSet};
use tauri::Emitter;

use ed25519_dalek::VerifyingKey;
use human_money_core::crypto::get_pubkey_from_user_id;
use human_money_core::models::profile::UserIdentity;
use human_money_core::models::secure_container::{PayloadType, SecureContainer};
use humoco_market::{
    is_own_dummy_post_box, prepare_post_senders, try_open_post_box_prepared,
    PAYLOAD_MESSAGE_THREAD_REPLY_V1, PAYLOAD_MESSAGE_THREAD_START_V1, PAYLOAD_POST_RECEIPT_V1,
    POST_SLOT_MAGIC, POST_TTL_SECS,
};
use log::warn;
use sha2::Digest;

use crate::models::{
    FrontendAppNotice, FrontendError, FrontendPendingTolerancePayment, FrontendPostInboxSummary,
    FrontendPostSyncResult, FrontendSyncDescriptor,
};
use crate::services::common::are_dids_equal;
use crate::settings::{SecurityPolicy, UiPreferences};
use crate::state::{
    load_store_opt, load_store_or_default, AppState, StoredPostState, STORE_MARKET_CARDS,
    STORE_POST_STATE,
};
use crate::sync_client;

use super::handlers::{
    dispatch_post_payload, PostDispatchOutcome, PostDispatchStats, PostEnvelopeContext,
};
use super::{
    clamp_post_ts, commit_post_state_and_reconcile_notices, load_post_poll_cache_with_service,
    load_post_state_read_only_for_session, merge_and_save_post_poll_cache,
    merge_and_save_post_state, push_pruned_outbox_tag16, resolve_counterparty_info_for_session,
    save_post_state_with_service, scoped_processed_msg_key, CounterpartyInfoResolver,
};
use crate::services::post_service::outbox::flush_post_slots_impl;
use crate::services::sync_endpoints::{
    is_endpoint_revoked, normalize_sync_url, sanitize_untrusted_sync_descriptors,
};

const MAX_POST_SLOTS_PER_SERVER: usize = 64;
const MAX_POST_SLOTS_TOTAL: usize = 256;
const MAX_UNTRUSTED_CARD_POST_TARGETS: usize = 64;
const MAX_UNTRUSTED_CARD_POST_SLOTS: usize = 64;
pub const POST_POLL_COOLDOWN_SECS: u64 = 30;
const MAX_POST_MSG_ID_LEN: usize = 128;

/// Marks an asynchronous message thread as read atomically under `state.service`.
pub fn mark_message_thread_read_impl(
    thread_id: String,
    password: Option<String>,
    state: &AppState,
) -> Result<(), FrontendError> {
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::DailyPay, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let mut post_state: StoredPostState =
        load_store_or_default(&mut service, STORE_POST_STATE, pw).map_err(FrontendError::from)?;
    let mut changed = false;
    for thread in &mut post_state.message_threads {
        if thread.thread_id == thread_id && thread.unread {
            thread.unread = false;
            changed = true;
        }
    }
    if changed {
        commit_post_state_and_reconcile_notices(state, &mut service, &post_state, pw)?;
    } else {
        let _ = state.reconcile_app_notices_with_post_state(&mut service, &post_state, pw)?;
    }
    Ok(())
}

/// Dismisses (deletes) an asynchronous message thread and frees any incoming rate-tracker slot.
pub fn dismiss_message_thread_impl(
    thread_id: String,
    password: Option<String>,
    state: &AppState,
) -> Result<(), FrontendError> {
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::DailyPay, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let mut post_state: StoredPostState =
        load_store_or_default(&mut service, STORE_POST_STATE, pw).map_err(FrontendError::from)?;
    let keys_to_resolve: Vec<(String, String)> = post_state
        .message_threads
        .iter()
        .filter(|t| t.thread_id == thread_id)
        .filter_map(|t| {
            get_pubkey_from_user_id(&t.counterparty_did).ok().map(|pk| {
                (
                    hex::encode(pk.as_bytes()),
                    super::message_rate_limit_key(&t.context),
                )
            })
        })
        .collect();
    for (sender_hex, context_key) in keys_to_resolve {
        post_state
            .message_rate_tracker
            .resolve_thread(&sender_hex, &context_key);
    }
    let before = post_state.message_threads.len();
    post_state
        .message_threads
        .retain(|t| t.thread_id != thread_id);
    if post_state.message_threads.len() != before {
        commit_post_state_and_reconcile_notices(state, &mut service, &post_state, pw)?;
    } else {
        let _ = state.reconcile_app_notices_with_post_state(&mut service, &post_state, pw)?;
    }
    Ok(())
}

/// Confirms and commits a parked PoST payment that was held for recovery tolerance confirmation.
pub async fn confirm_pending_post_payment_impl(
    app: Option<&tauri::AppHandle>,
    msg_id: String,
    password: Option<String>,
    state: &AppState,
) -> Result<crate::models::ReceiveSuccessPayload, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::Full,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let all_standards = crate::services::common::load_all_standard_tomls(app, None);

    let _post_guard = state.post_op_lock.lock().await;
    let now_secs = sync_client::current_unix_timestamp();

    let probe_container_bytes = state.with_session_required(
        &session,
        "Active wallet session changed before probing pending tolerance payment",
        |service| {
            let post_state = super::load_post_state_with_service(service, pw)?;
            let item = post_state
                .pending_tolerance_payments
                .iter()
                .find(|p| p.msg_id == msg_id)
                .ok_or_else(|| {
                    FrontendError::from("Pending tolerance payment not found".to_string())
                })?;
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(&item.container_b64)
                .map_err(|e| {
                    FrontendError::from(format!(
                        "Corrupt stored pending tolerance payment bytes: {}",
                        e
                    ))
                })
        },
    )?;

    let owned_outgoing_states =
        crate::services::l2_anchor_service::probe_incoming_bundle_outgoing_slots(
            state,
            &session,
            &probe_container_bytes,
            pw,
        )
        .await?;
    let borrowed_outgoing_states: Vec<(String, human_money_core::ObservedSlotState<'_>)> =
        owned_outgoing_states
            .iter()
            .map(|(vid, obs)| (vid.clone(), obs.as_observed()))
            .collect();

    enum ConfirmCommitOutcome {
        Committed {
            payload: Box<crate::models::ReceiveSuccessPayload>,
            is_conflict: bool,
            queued_ack: bool,
        },
        CoreError {
            err: human_money_core::Error,
            queued_ack: bool,
        },
    }

    let outcome = state.with_session_required(
        &session,
        "Active wallet session changed before pending tolerance payment could be confirmed",
        |service| {
            let mut post_state = super::load_post_state_with_service(service, pw)?;
            let baseline = post_state.clone();
            let item = post_state
                .pending_tolerance_payments
                .iter()
                .find(|p| p.msg_id == msg_id)
                .cloned()
                .ok_or_else(|| {
                    FrontendError::from("Pending tolerance payment not found".to_string())
                })?;

            use base64::Engine as _;
            let container_bytes = base64::engine::general_purpose::STANDARD
                .decode(&item.container_b64)
                .map_err(|e| {
                    FrontendError::from(format!(
                        "Corrupt stored pending tolerance payment bytes: {}",
                        e
                    ))
                })?;

            let tag16_opt: Option<[u8; 16]> = hex::decode(&item.tag16_hex)
                .ok()
                .and_then(|bytes| bytes.try_into().ok());
            let ack_ctx = tag16_opt.and_then(|tag16| {
                let my_identity = service.with_wallet_and_identity(|_, id| id.clone()).ok()?;
                let sync_ctx =
                    crate::services::common::SyncIdentityContext::from_service(service, pw).ok()?;
                let security_policy = state.get_or_load_security_policy(service, pw).ok()?;
                let own_sync_fe = state
                    .get_or_load_own_sync_descriptor(service, pw)
                    .ok()
                    .flatten()
                    .map(|d| {
                        let mut fe: FrontendSyncDescriptor = d.into();
                        if fe.status.trim().is_empty() {
                            fe.status = "active".to_string();
                        }
                        fe
                    });
                let own_reply_syncs = super::collect_own_reply_syncs_with_own(
                    &security_policy,
                    own_sync_fe.as_ref(),
                );
                Some((my_identity, sync_ctx.my_ed_sk, tag16, own_reply_syncs))
            });
            let mut queued_ack = false;
            let queue_confirm_ack = |ps: &mut StoredPostState, bundle_id: Option<&str>| -> bool {
                let Some((my_identity, my_ed_sk, tag16, own_reply_syncs)) = &ack_ctx else {
                    return false;
                };
                super::queue_receipt(
                    ps,
                    my_identity,
                    my_ed_sk,
                    &item.sender_did,
                    &item.msg_id,
                    tag16,
                    bundle_id,
                    own_reply_syncs,
                    now_secs,
                );
                true
            };

            let is_conflict = item.l2_evidence.as_ref().is_some_and(|e| e.is_conflict);
            match super::handlers::commit_post_transaction_bundle(
                service,
                state,
                app,
                &container_bytes,
                &all_standards,
                item.l2_evidence.as_ref(),
                &borrowed_outgoing_states,
                true,
                pw,
                &baseline,
                &post_state,
                |ps, result| {
                    ps.pending_tolerance_payments.retain(|p| {
                        p.msg_id != item.msg_id || !are_dids_equal(&p.sender_did, &item.sender_did)
                    });
                    ps.processed_msg_ids.insert(
                        scoped_processed_msg_key(&item.sender_did, &item.msg_id),
                        now_secs,
                    );
                    if queue_confirm_ack(ps, Some(&result.header.bundle_id)) {
                        queued_ack = true;
                    }
                },
            )? {
                super::handlers::PostBundleCommitResult::Committed { result, .. } => {
                    let payload =
                        crate::services::transfer_service::build_receive_success_payload_from_result(
                            service,
                            state,
                            &container_bytes,
                            *result,
                            format!("post-{}", item.msg_id),
                            pw,
                        )?;
                    Ok(ConfirmCommitOutcome::Committed {
                        payload: Box::new(payload),
                        is_conflict,
                        queued_ack,
                    })
                }
                super::handlers::PostBundleCommitResult::CoreError(e) => {
                    let is_duplicate =
                        matches!(e, human_money_core::Error::BundleAlreadyProcessed { .. });
                    let is_stale = matches!(
                        e,
                        human_money_core::Error::BundlePredatesCurrentEpoch
                            | human_money_core::Error::BundleAlreadySpentOnL2 { .. }
                    ) || is_duplicate;
                    if is_stale {
                        post_state.pending_tolerance_payments.retain(|p| {
                            p.msg_id != item.msg_id
                                || !are_dids_equal(&p.sender_did, &item.sender_did)
                        });
                        post_state.processed_msg_ids.insert(
                            scoped_processed_msg_key(&item.sender_did, &item.msg_id),
                            now_secs,
                        );
                        if is_duplicate && queue_confirm_ack(&mut post_state, None) {
                            queued_ack = true;
                        }
                        super::merge_post_state_with_service(
                            service,
                            &baseline,
                            &mut post_state,
                            pw,
                        )?;
                        save_post_state_with_service(state, service, &post_state, pw)?;
                    }
                    Ok(ConfirmCommitOutcome::CoreError { err: e, queued_ack })
                }
            }
        },
    )?;

    match outcome {
        ConfirmCommitOutcome::Committed {
            payload,
            is_conflict,
            queued_ack,
        } => {
            if queued_ack {
                state.wake_sync_coordinator(crate::state::SyncWakeRequest {
                    post: true,
                    ..Default::default()
                });
            }
            if is_conflict {
                if let Some(app_handle) = app {
                    use tauri::Emitter;
                    let _ = app_handle.emit("humoco://conflicts-updated", ());
                }
            }
            Ok(*payload)
        }
        ConfirmCommitOutcome::CoreError { err, queued_ack } => {
            if queued_ack {
                state.wake_sync_coordinator(crate::state::SyncWakeRequest {
                    post: true,
                    ..Default::default()
                });
            }
            Err(FrontendError::from(err))
        }
    }
}

/// Dismisses a pending sign request, WoT handshake, inquiry, unsupported notice, or tolerance payment atomically under `state.service`.
pub fn dismiss_pending_post_item_impl(
    item_kind: String,
    id: String,
    password: Option<String>,
    state: &AppState,
) -> Result<(), FrontendError> {
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::DailyPay, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let mut post_state: StoredPostState =
        load_store_or_default(&mut service, STORE_POST_STATE, pw).map_err(FrontendError::from)?;
    match item_kind.as_str() {
        "sign_request" => {
            post_state.pending_sign_requests.retain(|r| r.msg_id != id);
        }
        "wot_handshake" => {
            let scoped_to_remove: Vec<String> = post_state
                .pending_wot_handshakes
                .iter()
                .filter(|h| {
                    h.msg_id == id || scoped_processed_msg_key(&h.sender_did, &h.msg_id) == id
                })
                .map(|h| scoped_processed_msg_key(&h.sender_did, &h.msg_id))
                .collect();
            for key in scoped_to_remove {
                post_state.pending_wot_packages_by_msg_id.remove(&key);
            }
            post_state.pending_wot_packages_by_msg_id.remove(&id);
            post_state.pending_wot_handshakes.retain(|h| {
                h.msg_id != id && scoped_processed_msg_key(&h.sender_did, &h.msg_id) != id
            });
        }
        "unsupported" => {
            post_state.unsupported_messages.retain(|u| u.msg_id != id);
        }
        "tolerance_payment" => {
            post_state
                .pending_tolerance_payments
                .retain(|p| p.msg_id != id);
        }
        "payment_request" => {
            post_state
                .pending_payment_requests
                .retain(|r| r.msg_id != id && r.request_id != id);
        }
        other => {
            return Err(FrontendError::from(format!(
                "Unknown pending post item kind: {}",
                other
            )));
        }
    }
    commit_post_state_and_reconcile_notices(state, &mut service, &post_state, pw)
}

/// Returns the current Post inbox summary enriched with counterparty contact metadata.
pub fn get_post_inbox_summary_impl(
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostInboxSummary, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::Unlocked,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let mut post_state = load_post_state_read_only_for_session(state, &session, pw)?;
    let unacknowledged_payments = post_state
        .outbox_entries
        .iter()
        .filter(|e| e.deposited_server_count > 0)
        .filter_map(|e| e.bundle_id.clone())
        .collect();
    let resolver = CounterpartyInfoResolver::load_for_session_read_only(state, &session, pw)?;

    for thread in &mut post_state.message_threads {
        let (name, pic, is_contact) = resolver.resolve(&thread.counterparty_did);
        thread.counterparty_name = name;
        thread.counterparty_picture_url = pic;
        thread.is_contact = is_contact;
    }
    post_state
        .message_threads
        .sort_by(|a, b| b.updated_at.cmp(&a.updated_at));

    for req in &mut post_state.pending_sign_requests {
        let (name, _, _) = resolver.resolve(&req.sender_did);
        if name.is_some() {
            req.sender_name = name;
        }
    }

    for hs in &mut post_state.pending_wot_handshakes {
        let (name, _, _) = resolver.resolve(&hs.sender_did);
        if name.is_some() {
            hs.sender_name = name;
        }
    }

    for item in &mut post_state.unsupported_messages {
        if item.sender_name.is_none() {
            let (name, _, _) = resolver.resolve(&item.sender_did);
            item.sender_name = name;
        }
    }

    for req in &mut post_state.pending_payment_requests {
        let (name, _, _) = resolver.resolve(&req.sender_did);
        if name.is_some() {
            req.sender_name = name;
        }
    }

    let pending_tolerance_payments = post_state
        .pending_tolerance_payments
        .into_iter()
        .map(|p| {
            let sender_name = p.sender_name.or_else(|| resolver.resolve(&p.sender_did).0);
            FrontendPendingTolerancePayment {
                msg_id: p.msg_id,
                sender_did: p.sender_did,
                sender_name,
                created_at: p.created_at,
                zone: p.zone,
                error_message: p.error_message,
                has_conflict: p.l2_evidence.is_some_and(|e| e.is_conflict),
            }
        })
        .collect();

    Ok(FrontendPostInboxSummary {
        pending_sign_requests: post_state.pending_sign_requests,
        pending_wot_handshakes: post_state.pending_wot_handshakes,
        pending_payment_requests: post_state.pending_payment_requests,
        message_threads: post_state.message_threads,
        unacknowledged_payments,
        unsupported_messages: post_state.unsupported_messages,
        pending_tolerance_payments,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PostPollTarget {
    Direct { read_url: String, slot_id: String },
    Index { read_url: String },
}

#[derive(Default)]
struct TieredPostPollTargets {
    tier1_own: Vec<PostPollTarget>,
    tier2_trusted: Vec<PostPollTarget>,
    tier3_untrusted_cards: Vec<PostPollTarget>,
}

fn push_sync_poll_target(
    dest: &mut Vec<PostPollTarget>,
    seen: &mut HashSet<(String, Option<String>)>,
    descriptors: &[FrontendSyncDescriptor],
    disabled_set: &HashSet<String>,
) {
    for d in descriptors {
        if is_endpoint_revoked(&d.status)
            || crate::services::sync_endpoints::is_url_in_disabled_set(disabled_set, d)
            || sync_client::validate_sync_read_url(&d.read_url).is_err()
        {
            continue;
        }
        let read_url = d.read_url.trim().to_string();
        let norm_read = normalize_sync_url(&read_url);
        if norm_read.is_empty() {
            continue;
        }
        if let Some(ref sid) = d.slot_id {
            let sid_trimmed = sid.trim();
            if humoco_market::parse_ed25519_pubkey_hex64(sid_trimmed).is_err() {
                continue;
            }
            let sid_lower = sid_trimmed.to_ascii_lowercase();
            if seen.insert((norm_read, Some(sid_lower.clone()))) {
                dest.push(PostPollTarget::Direct {
                    read_url,
                    slot_id: sid_lower,
                });
            }
        } else if seen.insert((norm_read, None)) {
            dest.push(PostPollTarget::Index { read_url });
        }
    }
}

pub(super) type AuthorizedSenderKey = (String, VerifyingKey);
pub(super) struct AuthorizedSenders {
    pub(super) full: Vec<AuthorizedSenderKey>,
    pub(super) card_signers: Vec<AuthorizedSenderKey>,
    pub(super) messaging: Vec<AuthorizedSenderKey>,
}

fn has_active_messaging_listing(
    state: &AppState,
    service: &mut human_money_core::app_service::AppService,
    now_secs: u64,
    password: Option<&str>,
) -> bool {
    crate::services::market_service::load_own_market_profile_state(state, service, password)
        .ok()
        .map(|stored| {
            stored.published
                && (stored.allow_inquiries
                    || stored
                        .ads
                        .iter()
                        .any(|a| a.is_published_active(now_secs) && a.ad.allow_inquiries))
        })
        .unwrap_or(false)
}

struct PollSourceParams<'a> {
    security_policy: &'a SecurityPolicy,
    ui_prefs: &'a UiPreferences,
    post_state: &'a StoredPostState,
    now_secs: u64,
    password: Option<&'a str>,
}

fn collect_candidate_slot_sources(
    state: &AppState,
    session: &crate::session::SessionToken,
    params: &PollSourceParams<'_>,
) -> Result<TieredPostPollTargets, FrontendError> {
    let PollSourceParams {
        security_policy,
        ui_prefs,
        post_state,
        now_secs,
        password,
    } = *params;
    state.with_session_required(
        session,
        "Active wallet session changed while collecting post slot sources",
        |service| {
            let mut targets = TieredPostPollTargets::default();
            let mut seen_targets: HashSet<(String, Option<String>)> = HashSet::new();
            let disabled_set: HashSet<String> = security_policy
                .disabled_sync_urls
                .iter()
                .map(|u| normalize_sync_url(u))
                .filter(|u| !u.is_empty())
                .collect();

            let own_sync_fe = if let Ok(Some(own_desc)) =
                state.get_or_load_own_sync_descriptor(service, password)
            {
                let mut fe: FrontendSyncDescriptor = own_desc.into();
                if fe.status.trim().is_empty() || fe.status.eq_ignore_ascii_case("unverified") {
                    fe.status = "active".to_string();
                }
                push_sync_poll_target(
                    &mut targets.tier1_own,
                    &mut seen_targets,
                    std::slice::from_ref(&fe),
                    &disabled_set,
                );
                Some(fe)
            } else {
                None
            };

            push_sync_poll_target(
                &mut targets.tier1_own,
                &mut seen_targets,
                &security_policy.market_selected_syncs,
                &disabled_set,
            );

            let is_public_enabled = |pd: &crate::settings::StoredPublicSync| -> bool {
                if !pd.enabled
                    || is_endpoint_revoked(&pd.status)
                    || pd.status.trim().eq_ignore_ascii_case("pending_auth")
                    || pd.access_pubkey.trim().is_empty()
                    || pd.read_url.trim().is_empty()
                    || (!pd.authorized_channels.is_empty()
                        && !pd.authorized_channels.iter().any(|c| c == "post"))
                {
                    return false;
                }
                let nw = normalize_sync_url(&pd.write_url);
                let nr = normalize_sync_url(&pd.read_url);
                (nw.is_empty() || !disabled_set.contains(&nw))
                    && (nr.is_empty() || !disabled_set.contains(&nr))
            };
            let active_top3_norm_writes: HashSet<String> =
                crate::services::sync_endpoints::resolve_active_prioritized_sync_descriptors(
                    security_policy,
                    own_sync_fe.as_ref(),
                    &[],
                    Some("post"),
                    Some(humoco_market::MAX_CARD_DROPS),
                )
                .into_iter()
                .map(|d| normalize_sync_url(&d.write_url))
                .filter(|u| !u.is_empty())
                .collect();
            let is_active_public_slot = |pd: &crate::settings::StoredPublicSync| -> bool {
                is_public_enabled(pd)
                    && active_top3_norm_writes.contains(&normalize_sync_url(&pd.write_url))
            };

            for pd in &security_policy.public_syncs {
                if is_active_public_slot(pd) {
                    let read_url = pd.read_url.trim().to_string();
                    let norm_read = normalize_sync_url(&read_url);
                    let sid_lower = pd.access_pubkey.trim().to_ascii_lowercase();
                    if !norm_read.is_empty()
                        && humoco_market::parse_ed25519_pubkey_hex64(&sid_lower).is_ok()
                        && seen_targets.insert((norm_read, Some(sid_lower.clone())))
                    {
                        targets.tier1_own.push(PostPollTarget::Direct {
                            read_url,
                            slot_id: sid_lower,
                        });
                    }
                }
            }

            // Tier 2: trusted local state (contacts, active sign requests, message threads)
            if let Ok(contacts) = state.load_contacts(service, password) {
                for c in contacts {
                    push_sync_poll_target(
                        &mut targets.tier2_trusted,
                        &mut seen_targets,
                        &c.syncs,
                        &disabled_set,
                    );
                }
            }
            for req in &post_state.pending_sign_requests {
                push_sync_poll_target(
                    &mut targets.tier2_trusted,
                    &mut seen_targets,
                    &req.reply_syncs,
                    &disabled_set,
                );
            }
            for thread in &post_state.message_threads {
                push_sync_poll_target(
                    &mut targets.tier2_trusted,
                    &mut seen_targets,
                    &thread.reply_syncs,
                    &disabled_set,
                );
            }

            // Tier 3: untrusted CardStore drops, prioritized by hops ASC -> received_at DESC -> DID ASC
            let has_messaging_listing =
                has_active_messaging_listing(state, service, now_secs, password);
            if ui_prefs.post_accept_from_contacts || has_messaging_listing {
                match load_store_opt(service, STORE_MARKET_CARDS, password) {
                    Ok(Some(store)) => {
                        let mut ordered_cards: Vec<_> = store
                            .cards
                            .values()
                            .filter(|sc| {
                                (ui_prefs.post_accept_from_contacts && sc.hops <= 2)
                                    || has_messaging_listing
                            })
                            .collect();
                        ordered_cards.sort_by(|a, b| {
                            a.hops
                                .cmp(&b.hops)
                                .then_with(|| b.received_at.cmp(&a.received_at))
                                .then_with(|| a.card.payload.did.cmp(&b.card.payload.did))
                        });
                        for sc in ordered_cards {
                            if targets.tier3_untrusted_cards.len()
                                >= MAX_UNTRUSTED_CARD_POST_TARGETS
                            {
                                break;
                            }
                            let card_drops = sanitize_untrusted_sync_descriptors(
                                &sc.card.payload.drops,
                                humoco_market::MAX_CARD_DROPS,
                            );
                            push_sync_poll_target(
                                &mut targets.tier3_untrusted_cards,
                                &mut seen_targets,
                                &card_drops,
                                &disabled_set,
                            );
                        }
                        targets
                            .tier3_untrusted_cards
                            .truncate(MAX_UNTRUSTED_CARD_POST_TARGETS);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        log::warn!(
                            "Failed to load CardStore in collect_post_poll_targets: {}",
                            e
                        );
                    }
                }
            }

            Ok(targets)
        },
    )
}

pub(super) fn collect_authorized_post_senders(
    state: &AppState,
    session: &crate::session::SessionToken,
    ui_prefs: &UiPreferences,
    post_state: &StoredPostState,
    now_secs: u64,
    password: Option<&str>,
) -> Result<AuthorizedSenders, FrontendError> {
    state.with_session_required(
        session,
        "Active wallet session changed while collecting authorized post senders",
        |service| {
            let mut auth = Vec::new();
            let mut card_signers = Vec::new();
            let mut messaging = Vec::new();

            if let Ok((own_uid, own_pk)) =
                service.with_wallet_and_identity(|_, id| (id.user_id.clone(), id.public_key))
            {
                auth.push((own_uid, own_pk));
            }

            if ui_prefs.post_accept_from_contacts {
                if let Ok(contacts) = state.load_contacts(service, password) {
                    for c in contacts {
                        // Allow all explicitly saved AddressBook contacts (including unrated)
                        // so initial WotHandshakeAssertion and Direct message threads reach the inbox.
                        if let Ok(vk) = get_pubkey_from_user_id(&c.did) {
                            auth.push((c.did.clone(), vk));
                        }
                    }
                }
            }

            for entry in &post_state.outbox_entries {
                if let Ok(vk) = get_pubkey_from_user_id(&entry.recipient_did) {
                    auth.push((entry.recipient_did.clone(), vk));
                }
            }

            for item in &post_state.message_threads {
                if let Ok(vk) = get_pubkey_from_user_id(&item.counterparty_did) {
                    auth.push((item.counterparty_did.clone(), vk));
                }
            }

            let has_messaging_listing =
                has_active_messaging_listing(state, service, now_secs, password);

            match load_store_opt(service, STORE_MARKET_CARDS, password) {
                Ok(Some(cs)) => {
                    for sc in cs.cards.values() {
                        if let Ok(vk) = get_pubkey_from_user_id(&sc.card.payload.did) {
                            if ui_prefs.post_accept_from_contacts && sc.hops <= 2 {
                                card_signers.push((sc.card.payload.did.clone(), vk));
                            }
                            if has_messaging_listing {
                                messaging.push((sc.card.payload.did.clone(), vk));
                            }
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    log::warn!(
                        "Failed to load CardStore in collect_authorized_post_senders: {}",
                        e
                    );
                }
            }

            auth.sort_by(|a, b| a.1.as_bytes().cmp(b.1.as_bytes()));
            auth.dedup_by(|a, b| a.1.as_bytes() == b.1.as_bytes());

            card_signers.sort_by(|a, b| a.1.as_bytes().cmp(b.1.as_bytes()));
            card_signers.dedup_by(|a, b| a.1.as_bytes() == b.1.as_bytes());

            messaging.sort_by(|a, b| a.1.as_bytes().cmp(b.1.as_bytes()));
            messaging.dedup_by(|a, b| a.1.as_bytes() == b.1.as_bytes());

            Ok(AuthorizedSenders {
                full: auth,
                card_signers,
                messaging,
            })
        },
    )
}

fn compute_post_senders_fingerprint(
    my_did: &str,
    full: &[AuthorizedSenderKey],
    card_signers: &[AuthorizedSenderKey],
    messaging: &[AuthorizedSenderKey],
) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(b"HMC_POST_SENDERS_FP_V1\0");
    hasher.update(my_did.trim().as_bytes());
    for (tag, list) in [
        (b"full" as &[u8], full),
        (b"card", card_signers),
        (b"msg", messaging),
    ] {
        hasher.update(b"\0");
        hasher.update(tag);
        hasher.update((list.len() as u64).to_le_bytes());
        for (did, vk) in list {
            hasher.update((did.len() as u32).to_le_bytes());
            hasher.update(did.as_bytes());
            hasher.update(vk.as_bytes());
        }
    }
    hex::encode(hasher.finalize())
}

struct PostSlotDownloadOutcome {
    fetched_slots: Vec<(String, bool, Vec<u8>)>,
    health_updates: Vec<(String, bool)>,
    polled_syncs: usize,
    errors: Vec<String>,
    max_retry_after_secs: Option<u64>,
    candidate_index_headers: HashMap<String, (Option<String>, Option<String>)>,
    candidate_slot_etags: HashMap<String, (String, Option<String>)>,
    seen_index_slot_keys_by_read: HashMap<String, HashSet<String>>,
    incomplete_sources: HashSet<String>,
    had_trusted_incomplete_poll: bool,
}

fn record_post_sync_error(
    state: &AppState,
    url: &str,
    err: &sync_client::SyncClientError,
    max_retry_after_secs: &mut Option<u64>,
) {
    state.record_origin_cooldown_for_sync_error(url, err);
    if let Some(secs) = err.retry_after_secs() {
        *max_retry_after_secs = Some(max_retry_after_secs.map_or(secs, |prev| prev.max(secs)));
    }
}

fn build_post_slot_cache_key(kind: &str, norm_read: &str, slot_id: &str) -> String {
    format!("{}|{}|{}", kind, norm_read, slot_id)
}

#[allow(clippy::too_many_arguments)]
async fn poll_post_target_tier(
    state: &AppState,
    client: &reqwest::Client,
    targets: &[PostPollTarget],
    is_trusted_tier: bool,
    tier_fetched_cap: usize,
    use_conditional_cache: bool,
    cached_index_etags: &std::collections::BTreeMap<String, String>,
    cached_index_last_modified: &std::collections::BTreeMap<String, String>,
    cached_slot_etags: &std::collections::BTreeMap<String, String>,
    outcome: &mut PostSlotDownloadOutcome,
) {
    let mut tier_fetched_count = 0usize;
    for target in targets {
        match target {
            PostPollTarget::Direct { read_url, slot_id } => {
                if outcome.fetched_slots.len() >= MAX_POST_SLOTS_TOTAL
                    || tier_fetched_count >= tier_fetched_cap
                {
                    if is_trusted_tier {
                        outcome.had_trusted_incomplete_poll = true;
                    }
                    break;
                }
                let norm_read = normalize_sync_url(read_url);
                let Ok(pk) = humoco_market::parse_ed25519_pubkey_hex64(slot_id) else {
                    outcome.errors.push(format!(
                        "Skipped direct post slot poll due to invalid slot_id for {}",
                        read_url
                    ));
                    continue;
                };
                let base_slot_pk = hex::encode(pk);
                let direct_source = build_post_slot_cache_key("direct", &norm_read, &base_slot_pk);

                if state.is_origin_cooling_down(read_url, std::time::Instant::now()) {
                    outcome.incomplete_sources.insert(direct_source);
                    if is_trusted_tier {
                        outcome.had_trusted_incomplete_poll = true;
                    }
                    outcome.errors.push(format!(
                        "Poll of {} deferred: server origin cooling down after HTTP 429",
                        read_url
                    ));
                    continue;
                }
                outcome.polled_syncs += 1;
                let cached_slot_etag = if use_conditional_cache {
                    cached_slot_etags.get(&direct_source).map(String::as_str)
                } else {
                    None
                };
                match sync_client::get_slot(
                    client,
                    read_url,
                    &base_slot_pk,
                    "post",
                    cached_slot_etag,
                )
                .await
                {
                    Ok(sync_client::SlotFetchResult::Modified { bytes, etag }) => {
                        outcome.health_updates.push((read_url.clone(), true));
                        outcome
                            .candidate_slot_etags
                            .insert(direct_source.clone(), (direct_source.clone(), etag));
                        outcome
                            .fetched_slots
                            .push((direct_source, is_trusted_tier, bytes));
                        tier_fetched_count += 1;
                    }
                    Ok(sync_client::SlotFetchResult::NotFound) => {
                        outcome.health_updates.push((read_url.clone(), true));
                        outcome
                            .candidate_slot_etags
                            .insert(direct_source.clone(), (direct_source, None));
                    }
                    Ok(sync_client::SlotFetchResult::NotModified) => {
                        outcome.health_updates.push((read_url.clone(), true));
                    }
                    Err(e) => {
                        outcome.incomplete_sources.insert(direct_source);
                        if is_trusted_tier {
                            outcome.had_trusted_incomplete_poll = true;
                        }
                        record_post_sync_error(
                            state,
                            read_url,
                            &e,
                            &mut outcome.max_retry_after_secs,
                        );
                        let is_auth_rejection =
                            e.http_status().is_some_and(|s| s == 401 || s == 403);
                        if !e.is_local_validation() && !is_auth_rejection {
                            outcome.health_updates.push((read_url.clone(), false));
                        }
                        outcome.errors.push(format!(
                            "Failed to fetch direct post slot from {}: {}",
                            read_url, e
                        ));
                    }
                }
            }
            PostPollTarget::Index { read_url } => {
                let norm_read = normalize_sync_url(read_url);
                if outcome.fetched_slots.len() >= MAX_POST_SLOTS_TOTAL
                    || tier_fetched_count >= tier_fetched_cap
                {
                    outcome.incomplete_sources.insert(norm_read);
                    if is_trusted_tier {
                        outcome.had_trusted_incomplete_poll = true;
                    }
                    break;
                }
                if state.is_origin_cooling_down(read_url, std::time::Instant::now()) {
                    outcome.incomplete_sources.insert(norm_read);
                    if is_trusted_tier {
                        outcome.had_trusted_incomplete_poll = true;
                    }
                    outcome.errors.push(format!(
                        "Poll of {} deferred: server origin cooling down after HTTP 429",
                        read_url
                    ));
                    continue;
                }
                outcome.polled_syncs += 1;
                let cached_etag = if use_conditional_cache {
                    cached_index_etags.get(&norm_read).map(String::as_str)
                } else {
                    None
                };
                let cached_lm = if use_conditional_cache {
                    cached_index_last_modified
                        .get(&norm_read)
                        .map(String::as_str)
                } else {
                    None
                };
                match sync_client::list_index(client, read_url, cached_etag, cached_lm).await {
                    Ok(sync_client::IndexFetchResult::Modified {
                        entries,
                        etag,
                        last_modified,
                    }) => {
                        outcome.health_updates.push((read_url.clone(), true));
                        let mut server_post_count = 0usize;
                        let mut url_incomplete = false;
                        let mut seen_index_slot_keys = HashSet::new();
                        for entry in entries {
                            if entry.channel != "post" {
                                continue;
                            }
                            if server_post_count >= MAX_POST_SLOTS_PER_SERVER
                                || outcome.fetched_slots.len() >= MAX_POST_SLOTS_TOTAL
                                || tier_fetched_count >= tier_fetched_cap
                            {
                                url_incomplete = true;
                                break;
                            }
                            server_post_count += 1;
                            let slot_key =
                                build_post_slot_cache_key("index", &norm_read, &entry.id);
                            seen_index_slot_keys.insert(slot_key.clone());
                            let cached_slot_etag = if use_conditional_cache {
                                cached_slot_etags.get(&slot_key).map(String::as_str)
                            } else {
                                None
                            };
                            let entry_etag_norm = entry
                                .etag
                                .as_deref()
                                .and_then(sync_client::normalize_etag_token);
                            let cached_etag_norm =
                                cached_slot_etag.and_then(sync_client::normalize_etag_token);
                            if let (Some(e_et), Some(c_et)) = (&entry_etag_norm, &cached_etag_norm)
                            {
                                if e_et == c_et {
                                    continue;
                                }
                            }
                            match sync_client::get_slot(
                                client,
                                read_url,
                                &entry.id,
                                "post",
                                cached_slot_etag,
                            )
                            .await
                            {
                                Ok(sync_client::SlotFetchResult::Modified {
                                    bytes,
                                    etag: slot_etag,
                                }) => {
                                    let effective_etag = slot_etag.or(entry_etag_norm);
                                    outcome
                                        .candidate_slot_etags
                                        .insert(slot_key, (norm_read.clone(), effective_etag));
                                    outcome.fetched_slots.push((
                                        norm_read.clone(),
                                        is_trusted_tier,
                                        bytes,
                                    ));
                                    tier_fetched_count += 1;
                                }
                                Ok(sync_client::SlotFetchResult::NotFound) => {
                                    outcome
                                        .candidate_slot_etags
                                        .insert(slot_key, (norm_read.clone(), None));
                                }
                                Ok(sync_client::SlotFetchResult::NotModified) => {
                                    if cached_slot_etag.is_none() {
                                        if let Some(et) = entry_etag_norm {
                                            outcome
                                                .candidate_slot_etags
                                                .insert(slot_key, (norm_read.clone(), Some(et)));
                                        }
                                    }
                                }
                                Err(e) => {
                                    url_incomplete = true;
                                    record_post_sync_error(
                                        state,
                                        read_url,
                                        &e,
                                        &mut outcome.max_retry_after_secs,
                                    );
                                    outcome.errors.push(format!(
                                        "Failed to fetch post slot {} from {}: {}",
                                        entry.id, read_url, e
                                    ));
                                }
                            }
                        }
                        if url_incomplete {
                            outcome.incomplete_sources.insert(norm_read);
                            if is_trusted_tier {
                                outcome.had_trusted_incomplete_poll = true;
                            }
                        } else {
                            outcome
                                .seen_index_slot_keys_by_read
                                .insert(norm_read.clone(), seen_index_slot_keys);
                            outcome
                                .candidate_index_headers
                                .insert(norm_read, (etag, last_modified));
                        }
                    }
                    Ok(sync_client::IndexFetchResult::NotModified) => {
                        outcome.health_updates.push((read_url.clone(), true));
                    }
                    Err(e) => {
                        outcome.incomplete_sources.insert(norm_read);
                        if is_trusted_tier {
                            outcome.had_trusted_incomplete_poll = true;
                        }
                        record_post_sync_error(
                            state,
                            read_url,
                            &e,
                            &mut outcome.max_retry_after_secs,
                        );
                        let is_auth_rejection =
                            e.http_status().is_some_and(|s| s == 401 || s == 403);
                        if !e.is_local_validation() && !is_auth_rejection {
                            outcome.health_updates.push((read_url.clone(), false));
                        }
                        outcome.errors.push(format!(
                            "Failed to fetch post slot index from {}: {}",
                            read_url, e
                        ));
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_post_slots(
    state: &AppState,
    client: &reqwest::Client,
    targets: TieredPostPollTargets,
    use_conditional_cache: bool,
    cached_index_etags: &std::collections::BTreeMap<String, String>,
    cached_index_last_modified: &std::collections::BTreeMap<String, String>,
    cached_slot_etags: &std::collections::BTreeMap<String, String>,
) -> PostSlotDownloadOutcome {
    let mut outcome = PostSlotDownloadOutcome {
        fetched_slots: Vec::new(),
        health_updates: Vec::new(),
        polled_syncs: 0,
        errors: Vec::new(),
        max_retry_after_secs: None,
        candidate_index_headers: HashMap::new(),
        candidate_slot_etags: HashMap::new(),
        seen_index_slot_keys_by_read: HashMap::new(),
        incomplete_sources: HashSet::new(),
        had_trusted_incomplete_poll: false,
    };

    for (tier, is_trusted, cap) in [
        (targets.tier1_own.as_slice(), true, MAX_POST_SLOTS_TOTAL),
        (targets.tier2_trusted.as_slice(), true, MAX_POST_SLOTS_TOTAL),
        (
            targets.tier3_untrusted_cards.as_slice(),
            false,
            MAX_UNTRUSTED_CARD_POST_SLOTS,
        ),
    ] {
        poll_post_target_tier(
            state,
            client,
            tier,
            is_trusted,
            cap,
            use_conditional_cache,
            cached_index_etags,
            cached_index_last_modified,
            cached_slot_etags,
            &mut outcome,
        )
        .await;
    }

    outcome
}

fn open_verified_container(
    container: &SecureContainer,
    my_identity: &UserIdentity,
    sender_did: &str,
    errors: &mut Vec<String>,
) -> Option<Vec<u8>> {
    if container.et != human_money_core::models::secure_container::EncryptionType::Asymmetric {
        errors.push(format!(
            "Rejected PoST container with non-asymmetric encryption type: {:?}",
            container.et
        ));
        return None;
    }

    if let Err(e) = container.verify_integrity() {
        errors.push(format!("Integrity check failed: {}", e));
        return None;
    }

    // Anonymous/stealth `TransactionBundle` containers omit the outer signature per
    // `HMC-SEC-06-02` to prevent a permanent-key de-anonymization oracle; Core's
    // `open_and_verify_bundle` (`S05-F3`) enforces that only anonymous bundles omit
    // it and verifies `bundle.sender_signature`. All other payload types and signed
    // bundles MUST carry a valid container signature from `sender_did`.
    if container.c != PayloadType::TransactionBundle || !container.signature.is_empty() {
        if let Err(e) = container.verify_container_signature(sender_did) {
            errors.push(format!("Container signature check failed: {}", e));
            return None;
        }
    }

    match container.open(Some(my_identity), None) {
        Ok(b) => Some(b),
        Err(e) => {
            let allow_canonical_fallback = my_identity.user_id.contains('@')
                && !matches!(container.c, PayloadType::TransactionBundle)
                && container.c != PayloadType::Generic(PAYLOAD_POST_RECEIPT_V1.to_string());
            let alt_attempt = if allow_canonical_fallback {
                crate::state::canonicalize_did(&my_identity.user_id)
                    .ok()
                    .and_then(|can| {
                        let mut alt = my_identity.clone();
                        alt.user_id = can;
                        container.open(Some(&alt), None).ok()
                    })
            } else {
                None
            };
            if alt_attempt.is_some() {
                return alt_attempt;
            }
            if !matches!(
                e,
                human_money_core::VoucherCoreError::NotAnIntendedRecipient
            ) {
                errors.push(format!("Failed to open container payload: {}", e));
            }
            None
        }
    }
}

fn build_post_notices(
    stats: &PostDispatchStats,
    post_state: &StoredPostState,
    now_secs: u64,
) -> Vec<FrontendAppNotice> {
    let mut post_notices = Vec::new();
    if stats.imported_payments > 0 {
        post_notices.push(FrontendAppNotice {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "payment".to_string(),
            created_at: now_secs,
            read: false,
            imported_payments: stats.imported_payments,
            imported_receipts: 0,
            imported_signatures: 0,
            new_sign_requests: 0,
            new_wot_handshakes: 0,
            new_message_threads: 0,
            new_thread_messages: 0,
            imported_cards: 0,
            new_ads: 0,
            counterparty_name: None,
            thread_id: None,
        });
    }

    if !stats.message_notice_targets.is_empty() {
        let mut grouped: Vec<(String, Option<String>, usize, usize)> = Vec::new();
        for target in &stats.message_notice_targets {
            if !post_state
                .message_threads
                .iter()
                .any(|t| t.thread_id == target.thread_id && t.unread)
            {
                continue;
            }
            if let Some((_, existing_cp, new_t, new_m)) = grouped
                .iter_mut()
                .find(|(tid, _, _, _)| *tid == target.thread_id)
            {
                if existing_cp.is_none() {
                    *existing_cp = target.counterparty_name.clone();
                }
                if target.is_new_thread {
                    *new_t += 1;
                } else {
                    *new_m += 1;
                }
            } else {
                grouped.push((
                    target.thread_id.clone(),
                    target.counterparty_name.clone(),
                    usize::from(target.is_new_thread),
                    usize::from(!target.is_new_thread),
                ));
            }
        }
        for (thread_id, cp_name, new_message_threads, new_thread_messages) in grouped {
            post_notices.push(FrontendAppNotice {
                id: uuid::Uuid::new_v4().to_string(),
                kind: "message".to_string(),
                created_at: now_secs,
                read: false,
                imported_payments: 0,
                imported_receipts: 0,
                imported_signatures: 0,
                new_sign_requests: 0,
                new_wot_handshakes: 0,
                new_message_threads,
                new_thread_messages,
                imported_cards: 0,
                new_ads: 0,
                counterparty_name: cp_name,
                thread_id: Some(thread_id),
            });
        }
    }

    if stats.new_wot_handshakes > 0 || stats.new_sign_requests > 0 || stats.imported_signatures > 0
    {
        post_notices.push(FrontendAppNotice {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "trust".to_string(),
            created_at: now_secs,
            read: false,
            imported_payments: 0,
            imported_receipts: 0,
            imported_signatures: stats.imported_signatures,
            new_sign_requests: stats.new_sign_requests,
            new_wot_handshakes: stats.new_wot_handshakes,
            new_message_threads: 0,
            new_thread_messages: 0,
            imported_cards: 0,
            new_ads: 0,
            counterparty_name: None,
            thread_id: None,
        });
    }
    post_notices
}

/// Synchronizes Post channels: prunes expired outbox entries, polls peer and own Post slots,
/// decrypts and dispatches incoming payloads, flushes receipts/outbox, and records notices.
pub async fn sync_post_channels_impl(
    app: Option<&tauri::AppHandle>,
    is_wifi: Option<bool>,
    extra_standards: Option<&HashMap<String, String>>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostSyncResult, FrontendError> {
    sync_post_channels_with_options_impl(app, is_wifi, extra_standards, false, password, state)
        .await
}

pub async fn sync_post_channels_with_options_impl(
    app: Option<&tauri::AppHandle>,
    is_wifi: Option<bool>,
    extra_standards: Option<&HashMap<String, String>>,
    respect_cooldown: bool,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostSyncResult, FrontendError> {
    let (session, resolved_pw, ui_prefs, security_policy) = {
        let (mut service, resolved_pw) = state.authorize_and_lock_secret(
            crate::state::RequiredAccess::Unlocked,
            password.as_deref(),
        )?;
        let pw = resolved_pw.as_deref().map(String::as_str);
        let session = state.session_token_for_service(&service)?;
        let ui_prefs = state
            .get_or_load_ui_preferences(&mut service, pw)
            .map_err(FrontendError::from)?;
        let security_policy = state
            .get_or_load_security_policy(&mut service, pw)
            .map_err(FrontendError::from)?;
        (session, resolved_pw, ui_prefs, security_policy)
    };
    let pw = resolved_pw.as_deref().map(String::as_str);

    if ui_prefs.market_poll_wifi_only && is_wifi == Some(false) {
        return Ok(FrontendPostSyncResult {
            skipped_wifi_only: true,
            ..Default::default()
        });
    }

    let _post_guard = state.post_op_lock.lock().await;
    let client = sync_client::create_sync_http_client();
    let (signing_ctx, mut post_state, mut poll_cache) = state.with_session_required(
        &session,
        "Active wallet session changed while preparing post sync",
        |service| {
            let ps = crate::services::post_service::load_post_state_with_service(service, pw)?;
            let pc = load_post_poll_cache_with_service(service, pw)?;
            let my_identity = service
                .with_wallet_and_identity(|_w, id| id.clone())
                .map_err(FrontendError::from)?;
            let sync_ctx = crate::services::common::SyncIdentityContext::from_service(service, pw)?;
            let own_sync_fe = state
                .get_or_load_own_sync_descriptor(service, pw)
                .ok()
                .flatten()
                .map(|d| {
                    let mut fe: FrontendSyncDescriptor = d.into();
                    if fe.status.trim().is_empty() {
                        fe.status = "active".to_string();
                    }
                    fe
                });
            let own_reply_syncs = crate::services::post_service::collect_own_reply_syncs_with_own(
                &security_policy,
                own_sync_fe.as_ref(),
            );
            Ok((
                super::PostSigningContext {
                    identity: my_identity,
                    sync_ctx,
                    own_reply_syncs,
                },
                ps,
                pc,
            ))
        },
    )?;
    let mut baseline_post_state = post_state.clone();
    let baseline_poll_cache = poll_cache.clone();
    let now_secs = sync_client::current_unix_timestamp();

    let mut stats = PostDispatchStats::default();

    // 1. Pruning pass (§6.2)
    {
        let before_count = post_state.outbox_entries.len();
        let mut pruned_tags = std::mem::take(&mut post_state.pruned_outbox_tag16s);
        post_state.outbox_entries.retain(|e| {
            if now_secs.saturating_sub(e.created_at) <= POST_TTL_SECS {
                true
            } else {
                push_pruned_outbox_tag16(&mut pruned_tags, e.tag16_hex.clone());
                false
            }
        });
        post_state.pruned_outbox_tag16s = pruned_tags;
        stats.pruned_boxes += before_count - post_state.outbox_entries.len();
    }

    let skip_poll_cooldown = respect_cooldown
        && poll_cache
            .last_poll_at
            .is_some_and(|last| now_secs.saturating_sub(last) < POST_POLL_COOLDOWN_SECS);

    let (polled_syncs, download_retry_after, any_post_poll_succeeded) = if skip_poll_cooldown {
        (0usize, None, false)
    } else {
        // 2. Build candidate direct fetches and index URLs
        let poll_params = PollSourceParams {
            security_policy: &security_policy,
            ui_prefs: &ui_prefs,
            post_state: &post_state,
            now_secs,
            password: pw,
        };
        let targets = collect_candidate_slot_sources(state, &session, &poll_params)?;

        // 3. Build authorized_senders, card_signers, and messaging_only_senders
        let authorized_groups =
            collect_authorized_post_senders(state, &session, &ui_prefs, &post_state, now_secs, pw)?;
        let authorized_senders = authorized_groups.full;
        let card_signer_senders = authorized_groups.card_signers;
        let messaging_only_senders = authorized_groups.messaging;

        let senders_fp = compute_post_senders_fingerprint(
            &signing_ctx.identity.user_id,
            &authorized_senders,
            &card_signer_senders,
            &messaging_only_senders,
        );
        let use_conditional_cache =
            poll_cache.last_senders_fingerprint.as_deref() == Some(senders_fp.as_str());

        // 4. Download slots (no mutex held across `.await`)
        let PostSlotDownloadOutcome {
            fetched_slots,
            health_updates: post_sync_health_updates,
            polled_syncs,
            errors: download_errors,
            max_retry_after_secs: download_retry_after,
            candidate_index_headers,
            candidate_slot_etags,
            seen_index_slot_keys_by_read,
            mut incomplete_sources,
            had_trusted_incomplete_poll,
        } = download_post_slots(
            state,
            &client,
            targets,
            use_conditional_cache,
            &poll_cache.read_index_etags,
            &poll_cache.read_index_last_modified,
            &poll_cache.read_slot_etags,
        )
        .await;
        let any_post_poll_succeeded = post_sync_health_updates.iter().any(|(_, ok)| *ok);
        if !state.is_generation_current(session.generation) {
            return Ok(FrontendPostSyncResult::default());
        }
        stats.errors.extend(download_errors);

        if !post_sync_health_updates.is_empty() {
            let health_changed = state.with_session(&session, |service| {
                Ok(state.record_contact_sync_health_batch(
                    service,
                    &post_sync_health_updates,
                    now_secs,
                    pw,
                ))
            })?;
            let Some(changed) = health_changed else {
                return Ok(FrontendPostSyncResult::default());
            };
            if changed {
                if let Some(app_handle) = app {
                    let _ =
                        app_handle.emit("humoco://sync-status-updated", serde_json::Value::Null);
                }
            }
        }

        // 5. Decrypt all entries, sort by dependency rank & created_at, and dispatch
        enum SenderPrivilege {
            Full,
            CardSignerAndMaybeMessaging(bool),
            MessagingOnly,
        }
        struct DecryptedEnvelopeItem {
            dep_rank: u8,
            sender_did: String,
            tag16: [u8; 16],
            envelope: humoco_market::PostEnvelope,
            payload_type: PayloadType,
            decrypted_bytes: Vec<u8>,
            source_tag: String,
            is_trusted_tier: bool,
        }

        let mut decrypted_items: Vec<DecryptedEnvelopeItem> = Vec::new();
        let (prepared_authorized, prepared_card_signers, prepared_messaging_only) =
            if fetched_slots.is_empty() {
                (Vec::new(), Vec::new(), Vec::new())
            } else {
                (
                    prepare_post_senders(&signing_ctx.sync_ctx.my_ed_sk, &authorized_senders),
                    prepare_post_senders(&signing_ctx.sync_ctx.my_ed_sk, &card_signer_senders),
                    prepare_post_senders(&signing_ctx.sync_ctx.my_ed_sk, &messaging_only_senders),
                )
            };
        for (source_tag, is_trusted_tier, slot_bytes) in fetched_slots {
            if slot_bytes.len() > humoco_market::DROP_POST_MAX_BYTES {
                stats.errors.push(format!(
                    "Rejected oversized post slot ({} > {} bytes)",
                    slot_bytes.len(),
                    humoco_market::DROP_POST_MAX_BYTES
                ));
                continue;
            }
            if slot_bytes.len() < 10 || &slot_bytes[0..8] != POST_SLOT_MAGIC {
                continue;
            }

            let entries = match humoco_market::decode_post_slot(&slot_bytes) {
                Ok(e) => e,
                Err(e) => {
                    stats
                        .errors
                        .push(format!("Failed to decode post slot: {}", e));
                    continue;
                }
            };

            for box_entry in entries {
                if is_own_dummy_post_box(&signing_ctx.sync_ctx.master_seed, &box_entry) {
                    continue;
                }
                let tag16_hex = hex::encode(box_entry.tag16);
                if post_state
                    .outbox_entries
                    .iter()
                    .any(|e| e.tag16_hex == tag16_hex)
                {
                    continue;
                }

                let open_attempt = try_open_post_box_prepared(&prepared_authorized, &box_entry);
                let (matched_sender_did, envelope, privilege) = match open_attempt {
                    Ok(Some((did, env))) => (did, env, SenderPrivilege::Full),
                    Ok(None) => {
                        let card_attempt = if !prepared_card_signers.is_empty() {
                            try_open_post_box_prepared(&prepared_card_signers, &box_entry)
                                .ok()
                                .flatten()
                        } else {
                            None
                        };
                        if let Some((did, env)) = card_attempt {
                            let also_messaging = prepared_messaging_only
                                .iter()
                                .any(|s| are_dids_equal(&s.sender_did, &did));
                            (
                                did,
                                env,
                                SenderPrivilege::CardSignerAndMaybeMessaging(also_messaging),
                            )
                        } else if !prepared_messaging_only.is_empty() {
                            match try_open_post_box_prepared(&prepared_messaging_only, &box_entry) {
                                Ok(Some((did, env))) => (did, env, SenderPrivilege::MessagingOnly),
                                _ => continue,
                            }
                        } else {
                            continue;
                        }
                    }
                    Err(e) => {
                        warn!("Error opening post box: {}", e);
                        continue;
                    }
                };

                let msg_id_trimmed = envelope.msg_id.trim();
                if msg_id_trimmed.is_empty()
                    || envelope.msg_id.len() > MAX_POST_MSG_ID_LEN
                    || envelope.msg_id.chars().any(char::is_control)
                {
                    stats
                        .errors
                        .push("Rejected PostEnvelope with invalid msg_id".to_string());
                    continue;
                }

                let sender_did = {
                    let Ok(parsed_sender) =
                        human_money_core::ValidatedUserId::parse(&envelope.sender_did)
                    else {
                        warn!("Rejected PostEnvelope with invalid sender_did");
                        continue;
                    };
                    let Ok(matched_pk) = get_pubkey_from_user_id(&matched_sender_did) else {
                        continue;
                    };
                    if parsed_sender.public_key() != &matched_pk {
                        warn!("Rejected PostEnvelope with mismatched sender_did public key");
                        continue;
                    }
                    parsed_sender.into_string()
                };

                let scoped_key = scoped_processed_msg_key(&sender_did, &envelope.msg_id);
                if post_state.processed_msg_ids.contains_key(&scoped_key) {
                    continue;
                }

                let container: SecureContainer =
                    match SecureContainer::from_json_bytes(&envelope.container_bytes) {
                        Ok(c) => c,
                        Err(e) => {
                            stats
                                .errors
                                .push(format!("Failed to parse SecureContainer: {}", e));
                            continue;
                        }
                    };

                let Some(decrypted_bytes) = open_verified_container(
                    &container,
                    &signing_ctx.identity,
                    &sender_did,
                    &mut stats.errors,
                ) else {
                    continue;
                };

                let is_messaging_payload = container.c
                    == PayloadType::Generic(PAYLOAD_MESSAGE_THREAD_START_V1.to_string())
                    || container.c
                        == PayloadType::Generic(PAYLOAD_MESSAGE_THREAD_REPLY_V1.to_string());
                let allowed_payload = match privilege {
                    SenderPrivilege::Full => true,
                    SenderPrivilege::CardSignerAndMaybeMessaging(also_messaging) => {
                        container.c == PayloadType::VoucherForSigning
                            || (also_messaging && is_messaging_payload)
                    }
                    SenderPrivilege::MessagingOnly => is_messaging_payload,
                };
                if !allowed_payload {
                    continue;
                }

                let dep_rank = match &container.c {
                    PayloadType::TrustAssertion => 0,
                    PayloadType::Generic(ref s)
                        if s == PAYLOAD_MESSAGE_THREAD_START_V1
                            || s == humoco_market::PAYLOAD_GUARDIAN_ASSIGN_V1 =>
                    {
                        0
                    }
                    PayloadType::Generic(ref s)
                        if s == PAYLOAD_MESSAGE_THREAD_REPLY_V1
                            || s == humoco_market::PAYLOAD_GUARDIAN_LOCATOR_V1 =>
                    {
                        2
                    }
                    _ => 1,
                };

                decrypted_items.push(DecryptedEnvelopeItem {
                    dep_rank,
                    sender_did,
                    tag16: box_entry.tag16,
                    envelope,
                    payload_type: container.c.clone(),
                    decrypted_bytes,
                    source_tag: source_tag.clone(),
                    is_trusted_tier,
                });
            }
        }

        decrypted_items.sort_by(|a, b| {
            a.dep_rank
                .cmp(&b.dep_rank)
                .then(a.envelope.created_at.cmp(&b.envelope.created_at))
                .then_with(|| a.envelope.msg_id.cmp(&b.envelope.msg_id))
        });

        let mut any_trusted_retry_later = false;
        for item in decrypted_items {
            let scoped_key = scoped_processed_msg_key(&item.sender_did, &item.envelope.msg_id);
            if post_state.processed_msg_ids.contains_key(&scoped_key) {
                continue;
            }

            let env_ctx = PostEnvelopeContext {
                state,
                session: &session,
                app,
                extra_standards,
                password: pw,
                my_identity: &signing_ctx.identity,
                my_ed_sk: &signing_ctx.sync_ctx.my_ed_sk,
                own_reply_syncs: &signing_ctx.own_reply_syncs,
                sender_did: &item.sender_did,
                envelope: &item.envelope,
                tag16: &item.tag16,
                decrypted_bytes: &item.decrypted_bytes,
                now_secs,
            };
            match dispatch_post_payload(
                &env_ctx,
                &item.payload_type,
                &mut post_state,
                &mut baseline_post_state,
                &mut stats,
            )
            .await
            {
                PostDispatchOutcome::Handled => {
                    post_state.processed_msg_ids.insert(scoped_key, now_secs);
                    if !item.envelope.reply_drops.is_empty() {
                        let reply_dtos = sanitize_untrusted_sync_descriptors(
                            &item.envelope.reply_drops,
                            humoco_market::MAX_CARD_DROPS,
                        );
                        if !reply_dtos.is_empty() {
                            let committed = state.with_session(&session, |service| {
                                if let Err(e) = state.update_contact_from_card(
                                    service,
                                    &item.sender_did,
                                    &reply_dtos,
                                    None,
                                    pw,
                                ) {
                                    warn!(
                                        "Failed to update contact from PoST reply syncs: {}",
                                        e.message
                                    );
                                }
                                Ok(())
                            })?;
                            if committed.is_none() {
                                break;
                            }
                        }
                    }
                }
                PostDispatchOutcome::UnsupportedPayload { payload_type } => {
                    let (sender_name, _, _) = resolve_counterparty_info_for_session(
                        state,
                        &session,
                        &item.sender_did,
                        pw,
                    );
                    if !post_state.unsupported_messages.iter().any(|u| {
                        u.msg_id == item.envelope.msg_id
                            && are_dids_equal(&u.sender_did, &item.sender_did)
                    }) {
                        if post_state.unsupported_messages.len() >= 50 {
                            post_state.unsupported_messages.remove(0);
                        }
                        post_state.unsupported_messages.push(
                            crate::models::FrontendUnsupportedPostItem {
                                msg_id: item.envelope.msg_id.clone(),
                                sender_did: item.sender_did.clone(),
                                sender_name,
                                payload_type,
                                created_at: clamp_post_ts(item.envelope.created_at, now_secs),
                            },
                        );
                    }
                    post_state.processed_msg_ids.insert(scoped_key, now_secs);
                }
                PostDispatchOutcome::RetryLater => {
                    incomplete_sources.insert(item.source_tag);
                    if item.is_trusted_tier {
                        any_trusted_retry_later = true;
                    }
                }
            }
        }

        // Only advance ETag / Last-Modified & fingerprint caches for clean, non-truncated sources
        // that had zero RetryLater items or slot download failures.
        for (norm_read, (etag_opt, lm_opt)) in candidate_index_headers {
            if incomplete_sources.contains(&norm_read) {
                continue;
            }
            if let Some(et) = etag_opt {
                poll_cache.read_index_etags.insert(norm_read.clone(), et);
            } else {
                poll_cache.read_index_etags.remove(&norm_read);
            }
            if let Some(lm) = lm_opt {
                poll_cache.read_index_last_modified.insert(norm_read, lm);
            } else {
                poll_cache.read_index_last_modified.remove(&norm_read);
            }
        }
        for (slot_key, (source_tag, etag_opt)) in candidate_slot_etags {
            if incomplete_sources.contains(&source_tag) || incomplete_sources.contains(&slot_key) {
                continue;
            }
            if let Some(et) = etag_opt {
                poll_cache.read_slot_etags.insert(slot_key, et);
            } else {
                poll_cache.read_slot_etags.remove(&slot_key);
            }
        }
        for (norm_read, seen_keys) in seen_index_slot_keys_by_read {
            if incomplete_sources.contains(&norm_read) {
                continue;
            }
            let key_prefix = format!("index|{}|", norm_read);
            poll_cache
                .read_slot_etags
                .retain(|k, _| !k.starts_with(&key_prefix) || seen_keys.contains(k));
        }
        if polled_syncs > 0 && !had_trusted_incomplete_poll && !any_trusted_retry_later {
            poll_cache.last_senders_fingerprint = Some(senders_fp);
            poll_cache.last_poll_at = Some(now_secs);
        }

        (polled_syncs, download_retry_after, any_post_poll_succeeded)
    };

    // 6. Merge any concurrent local writes before flushing, only touching Sealed storage on real changes.
    if !state.is_generation_current(session.generation) {
        return Ok(FrontendPostSyncResult::default());
    }
    super::prune_expired_processed_msg_ids(&mut post_state.processed_msg_ids, now_secs);
    if post_state != baseline_post_state {
        merge_and_save_post_state(state, &session, &baseline_post_state, &mut post_state, pw)?;
        baseline_post_state = post_state.clone();
    }
    if poll_cache != baseline_poll_cache {
        merge_and_save_post_poll_cache(state, &session, &baseline_poll_cache, &mut poll_cache, pw)?;
    }

    let post_notices = build_post_notices(&stats, &post_state, now_secs);
    let pre_flush_sync_ts = if any_post_poll_succeeded {
        Some(now_secs)
    } else {
        None
    };
    if pre_flush_sync_ts.is_some() || !post_notices.is_empty() {
        let _ = state.with_session(&session, |service| {
            state.append_app_notices_with_service(service, pre_flush_sync_ts, post_notices, pw);
            let _ = state.reconcile_app_notices_with_post_state(service, &post_state, pw);
            Ok(())
        });
    }

    let flush_outcome =
        flush_post_slots_impl(state, &session, &mut post_state, None, &[], pw).await;
    let uploaded_to = flush_outcome.deposited_to;
    let retry_after_secs = match (download_retry_after, flush_outcome.max_retry_after_secs) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    stats.errors.extend(flush_outcome.errors);

    if !state.is_generation_current(session.generation) {
        return Ok(FrontendPostSyncResult::default());
    }
    if post_state != baseline_post_state {
        merge_and_save_post_state(state, &session, &baseline_post_state, &mut post_state, pw)?;
    }
    if uploaded_to > 0 && pre_flush_sync_ts.is_none() {
        let _ = state.with_session(&session, |service| {
            state.append_app_notices_with_service(service, Some(now_secs), Vec::new(), pw);
            Ok(())
        });
    }

    if !stats.errors.is_empty() {
        warn!(
            "Post sync degraded: error_count={}, imported_payments={}",
            stats.errors.len(),
            stats.imported_payments
        );
    }

    Ok(FrontendPostSyncResult {
        uploaded_to,
        polled_syncs,
        imported_payments: stats.imported_payments,
        imported_receipts: stats.imported_receipts,
        imported_signatures: stats.imported_signatures,
        new_sign_requests: stats.new_sign_requests,
        new_wot_handshakes: stats.new_wot_handshakes,
        new_payment_requests: stats.new_payment_requests,
        imported_wot_lists: stats.imported_wot_lists,
        new_message_threads: stats.new_message_threads,
        new_thread_messages: stats.new_thread_messages,
        new_tolerance_payments: stats.new_tolerance_payments,
        pruned_boxes: stats.pruned_boxes,
        deferred_outbox_boxes: flush_outcome.deferred_count,
        skipped_wifi_only: false,
        errors: stats.errors,
        retry_after_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::fs_helpers::TempDirGuard;
    use crate::state::save_store;

    fn make_unsigned_test_card(
        seed: u8,
        hops: u8,
        received_at: u64,
        drops: Vec<humoco_market::DropDescriptor>,
    ) -> (String, humoco_market::StoredCard) {
        let sk = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let did = human_money_core::crypto::create_user_id(&sk.verifying_key()).unwrap();
        let sc = humoco_market::StoredCard {
            card: humoco_market::SdCard {
                jws: "stub-jws".to_string(),
                payload: humoco_market::CardPayload {
                    did: did.clone(),
                    v: 1,
                    valid_until: received_at + 86_400,
                    max_hops: 2,
                    ad_count: 0,
                    allow_inquiries: false,
                    drops,
                    cosigner_veto_pub: None,
                    _sd: vec![],
                },
                disclosures: std::collections::BTreeMap::new(),
            },
            card_wire: "stub-wire".to_string(),
            hops,
            received_at,
        };
        (did, sc)
    }

    #[test]
    fn h8_300_card_drops_do_not_starve_own_or_contact_and_hop1_index_beats_hop2_direct() {
        let dir = TempDirGuard(crate::test_support::temp_test_dir("h8_tier_poll"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let bob = make_unsigned_test_card(2, 1, 100, vec![]).0;
        let own_idx = FrontendSyncDescriptor {
            write_url: "https://zzzz-own.example.org/sync.php".to_string(),
            read_url: "https://zzzz-own.example.org/d".to_string(),
            slot_id: None,
            drop_pub: "aa".repeat(32),
            status: "active".to_string(),
            ..Default::default()
        };
        let contact_slot = "bb".repeat(32);
        let contact_dir = FrontendSyncDescriptor {
            write_url: "https://yyyy-contact.example.org/sync.php".to_string(),
            read_url: "https://yyyy-contact.example.org/d".to_string(),
            slot_id: Some(contact_slot.clone()),
            drop_pub: "aa".repeat(32),
            status: "active".to_string(),
            ..Default::default()
        };
        let policy = SecurityPolicy {
            market_selected_syncs: vec![own_idx.clone()],
            ..Default::default()
        };
        {
            let mut s = state.lock_service().unwrap();
            let mut ab = crate::models::FrontendAddressBook::default();
            ab.contacts.insert(
                bob.clone(),
                crate::models::FrontendContact {
                    did: bob,
                    profile: Default::default(),
                    tags: vec![],
                    added_at: "2026-01-01T00:00:00Z".to_string(),
                    notes: None,
                    trust_level: Some(1),
                    desired_hops: None,
                    has_peer_list: false,
                    peer_list_updated_at: None,
                    syncs: vec![contact_dir.clone()],
                    cosigner_veto_pub: None,
                },
            );
            crate::state::save_store(&mut s, crate::state::STORE_ADDRESS_BOOK, &ab, Some(pw))
                .unwrap();

            let mut store = humoco_market::CardStore::default();
            let valid_drop_pub_c = hex::encode(
                ed25519_dalek::SigningKey::from_bytes(&[0x31u8; 32])
                    .verifying_key()
                    .as_bytes(),
            );
            let valid_drop_pub_d = hex::encode(
                ed25519_dalek::SigningKey::from_bytes(&[0x32u8; 32])
                    .verifying_key()
                    .as_bytes(),
            );
            for i in 0..300u16 {
                let (did, sc) = make_unsigned_test_card(
                    ((i % 240) + 10) as u8,
                    2,
                    1_000 + i as u64,
                    vec![humoco_market::DropDescriptor {
                        write_url: format!("https://0000-{i:03}.example.org/sync.php"),
                        read_url: format!("https://0000-{i:03}.example.org/d"),
                        slot_id: Some(format!("{:064x}", i + 1)),
                        drop_pub: valid_drop_pub_c.clone(),
                    }],
                );
                store.cards.insert(format!("{did}-{i}"), sc);
            }
            let (hop1_did, hop1_card) = make_unsigned_test_card(
                250,
                1,
                500,
                vec![humoco_market::DropDescriptor {
                    write_url: "https://hop1-card.example.org/sync.php".to_string(),
                    read_url: "https://hop1-card.example.org/d".to_string(),
                    slot_id: None,
                    drop_pub: valid_drop_pub_d,
                }],
            );
            store.cards.insert(hop1_did, hop1_card);
            save_store(&mut s, STORE_MARKET_CARDS, &store, Some(pw)).unwrap();
        }

        let ui_prefs = UiPreferences::default();
        let ps = StoredPostState::default();
        let params = PollSourceParams {
            security_policy: &policy,
            ui_prefs: &ui_prefs,
            post_state: &ps,
            now_secs: 2_000,
            password: Some(pw),
        };
        let targets = collect_candidate_slot_sources(&state, &auth.token, &params).unwrap();
        assert_eq!(
            targets.tier1_own,
            vec![PostPollTarget::Index {
                read_url: own_idx.read_url,
            }]
        );
        assert_eq!(
            targets.tier2_trusted,
            vec![PostPollTarget::Direct {
                read_url: contact_dir.read_url,
                slot_id: contact_slot,
            }]
        );
        assert_eq!(
            targets.tier3_untrusted_cards.len(),
            MAX_UNTRUSTED_CARD_POST_TARGETS
        );
        assert_eq!(
            targets.tier3_untrusted_cards[0],
            PostPollTarget::Index {
                read_url: "https://hop1-card.example.org/d".to_string(),
            }
        );
    }

    #[tokio::test]
    async fn h8_tier3_error_does_not_mark_trusted_poll_incomplete() {
        let dir = TempDirGuard(crate::test_support::temp_test_dir("h8_tier3_no_poison"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let client = sync_client::create_sync_http_client();
        let targets = TieredPostPollTargets {
            tier1_own: vec![],
            tier2_trusted: vec![],
            tier3_untrusted_cards: vec![PostPollTarget::Index {
                read_url: "http://127.0.0.1:9/d".to_string(),
            }],
        };
        let empty = std::collections::BTreeMap::new();
        let out =
            download_post_slots(&state, &client, targets, false, &empty, &empty, &empty).await;
        assert!(!out.errors.is_empty());
        assert!(!out.had_trusted_incomplete_poll);
    }
}
